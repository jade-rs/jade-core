"""Compare close-dash paragraph sides with Word's original print-layout masks."""
from itertools import groupby
import json
from struct import unpack_from
from zipfile import ZipFile

import pymupdf

from check_platform_coordinates import require
from compare_windows_borders import TOLERANCE_PT, intersect, rect, rectangles, uncovered
from extract_windows_emf import emf_glyphs
from generate_windows_mixed_paragraph_border_cases import COLOURS


SIDE_INKS = tuple(bytes.fromhex(COLOURS[side]) for side in ('left', 'right'))


def _mask_rows(record):
    x, y, width, height, rop, sx, sy = unpack_from('<4iI2i', record, 24)
    require(width > 0 and height > 0, 'Invalid EMF side rule bounds')
    if rop == 0x00f00021:  # PATCOPY
        require(len(record) == 100 and not any(unpack_from('<4I', record, 84)),
                'Unexpected source bitmap for an EMF solid rule')
        yield x, y, x + width, y + height
        return

    require(rop == 0x00b8074a, 'Unsupported EMF close-dash raster operation')
    transform = unpack_from('<6f', record, 52)
    require(transform[:4] == (1., 0., 0., 1.) and all(v.is_integer() for v in transform[4:]),
            'Unsupported EMF close-dash source transform')
    sx += int(transform[4])
    sy += int(transform[5])
    bmi, info_size, bits, bits_size = unpack_from('<4I', record, 84)
    require(info_size >= 52 and bmi >= 100 and bmi + info_size <= bits
            and bits + bits_size <= len(record), 'Invalid EMF close-dash bitmap offsets')
    header, cols, signed_rows, planes, depth, compression = unpack_from('<3i2HI', record, bmi)
    rows = abs(signed_rows)
    require((header, planes, depth, compression) == (40, 1, 32, 3)
            and unpack_from('<3I', record, bmi + 40) == (0xff0000, 0xff00, 0xff)
            and 4 * cols * rows == bits_size, 'Unsupported EMF close-dash mask format')
    require(0 <= sx <= cols - width and 0 <= sy <= rows - height, 'EMF mask crop is out of bounds')
    black, white = b'\0' * (width * 4), b'\xff' * (width * 4)
    scanlines = []
    for row in range(sy, sy + height):
        row_index = rows - row - 1 if signed_rows > 0 else row
        start = bits + 4 * (row_index * cols + sx)
        line = record[start:start + width * 4]
        require(line in (black, white), 'Expected an opaque or empty row in Word’s side mask')
        scanlines.append(line == black)
    top = y
    for painted, run in groupby(scanlines):
        bottom = top + len(list(run))
        if painted:
            yield x, top, x + width, bottom
        top = bottom


def emf_close_dash_sides(data, page, width, height):
    # Check the original whole-page record stream before reading its ink.
    emf_glyphs(data, page, width, height)
    state = dict(canvas=None, brush=None, clip=None, unsupported=False)
    brushes, stack = {}, []
    result = {color: [] for color in SIDE_INKS}
    offset = 0
    while offset < len(data):
        kind, size = unpack_from('<II', data, offset)
        record = data[offset:offset + size]
        if kind == 9:  # SETWINDOWEXTEX
            state['canvas'] = unpack_from('<ii', record, 8)
        elif kind == 39:  # CREATEBRUSHINDIRECT
            handle, style, color = unpack_from('<III', record, 8)
            brushes[handle] = bytes((color >> shift) & 255 for shift in (0, 8, 16)) if style == 0 else None
        elif kind == 37:
            handle, = unpack_from('<I', record, 8)
            if handle in brushes:
                state['brush'] = brushes[handle]
            elif 0x80000000 <= handle <= 0x80000005:
                state['brush'] = None
        elif kind == 40:
            brushes.pop(unpack_from('<I', record, 8)[0], None)
        elif kind == 33:
            stack.append(state.copy())
        elif kind == 34:
            relative, = unpack_from('<i', record, 8)
            state = stack[relative]
            del stack[relative:]
        elif kind in (10, 12):
            state['unsupported'] |= unpack_from('<ii', record, 8) != (0, 0)
        elif kind in (17, 35, 36, 98, 115, 119, 120):
            state['unsupported'] = True
        elif kind == 30:
            clip = unpack_from('<4i', record, 8)
            state['clip'] = clip if state['clip'] is None else intersect(state['clip'], clip) or (0, 0, 0, 0)
        elif kind == 76 and state['brush'] in result:
            require(size >= 100 and state['canvas'] is not None and not state['unsupported'],
                    'Unsupported EMF close-dash destination')
            sx, sy = width / state['canvas'][0], height / state['canvas'][1]
            for box in _mask_rows(record):
                if state['clip'] is not None:
                    box = intersect(box, state['clip'])
                if box:
                    result[state['brush']].append(tuple(v * factor for v, factor in zip(box, (sx, sy, sx, sy))))
        offset += size
    return result


def compare_close_dash_sides(capture_path, _word_pdf, native_pdf, fixture):
    with ZipFile(capture_path) as archive:
        capture = json.loads(archive.read('word/capture.json').decode('utf-8-sig'))
        original = next(doc for doc in capture['documents'] if doc['name'] == fixture)
        size = original['width_pt'], original['height_pt']
        references = [emf_close_dash_sides(archive.read(f"word/{page['file']}"), page['page'], *size)
                      for page in original['metafiles']]
    for color in SIDE_INKS:
        native = rectangles(native_pdf, ink=tuple(value / 255 for value in color))
        require(len(references) == len(native) and any(page[color] for page in references),
                f'{fixture}: missing Word side masks or rendered pages')
        for page, found in enumerate(zip(references, native), 1):
            expected, actual = found
            missing, extra = uncovered(expected[color], actual), uncovered(actual, expected[color])
            require(not missing and not extra,
                    f'{fixture}: page {page} close-dash side differs: missing {missing[:2]}, extra {extra[:2]}')


def _pdf_side_tiles(document, page, *, clipped=False):
    """Read Word side tiles with their binary soft-mask runs."""
    result = {colour: [] for colour in SIDE_INKS}
    masks = {entry[0]: entry[1] for entry in page.get_images(full=True)}
    sources = {}
    for record in page.get_image_info(xrefs=True):
        x0, y0, x1, y1 = rect(record['bbox'])
        height = y1 - y0
        period = 5 * (x1 - x0)
        complete = abs(height - period) <= .07
        if clipped is False and not complete:
            continue
        if clipped is True and (complete or not 2 * TOLERANCE_PT <= height < period):
            continue
        xref = record['xref']
        if xref not in sources:
            require(masks.get(xref), 'Expected a Word side tile with a soft mask')
            image = pymupdf.Pixmap(document, xref)
            mask = pymupdf.Pixmap(document, masks[xref])
            colour = bytes(image.pixel(0, 0))
            if clipped is not False and colour not in result:
                continue
            require(colour in result and image.n == 3 and mask.n == 1
                    and image.width == mask.width and image.height == mask.height,
                    'Unsupported Word side tile')
            alpha = mask.samples
            rows = []
            for line in range(mask.height):
                row = alpha[line * mask.stride:line * mask.stride + mask.width]
                require(row in (b'\x00' * mask.width, b'\xff' * mask.width), 'Nonuniform Word side mask row')
                if row[0]:
                    require(all(bytes(image.pixel(x, line)) == colour for x in range(mask.width)),
                            'Unexpected colour in Word side tile')
                rows.append(bool(row[0]))
            require(clipped is not False or any(rows), 'Word side tile contains no ink')
            sources[xref] = colour, rows
        colour, rows = sources[xref]
        require(record['transform'][1:3] == (0.0, 0.0), 'Word side tile is rotated')
        pixel_height = (y1 - y0) / len(rows)
        start = 0
        marks = []
        for painted, run in groupby(rows):
            end = start + len(list(run))
            if painted:
                marks.append((x0, y0 + start * pixel_height, x1, y0 + end * pixel_height))
            start = end
        result[colour].append(((x0, y0, x1, y1), marks))
    return result


def compare_close_leading_pdf(capture_path, word_pdf, native_pdf, fixture):
    compare_close_dash_sides(capture_path, word_pdf, native_pdf, fixture)
    with pymupdf.open(word_pdf) as document:
        tiles_by_colour = _pdf_side_tiles(document, document[0])
    for colour, tiles in tiles_by_colour.items():
        expected = []
        for _, marks in sorted(tiles, key=lambda tile: tile[0][1]):
            for mark in marks:
                if expected and mark[1] - expected[-1][3] <= .045:
                    x0, y0, x1, y1 = expected.pop()
                    expected.append((min(x0, mark[0]), y0, max(x1, mark[2]), max(y1, mark[3])))
                else:
                    expected.append(mark)
        require(len(expected) >= 3, f'{fixture}: expected repeated Word side dashes')
        # Compare uncut marks inside the repeating tiles. The first and
        # last marks can be clipped by the border and by the final tile.
        top = (expected[0][3] + expected[1][1]) * .5
        bottom = (expected[-2][3] + expected[-1][1]) * .5
        native = rectangles(native_pdf, ink=tuple(value / 255 for value in colour))[0]
        actual = sorted((mark for mark in native if top < (mark[1] + mark[3]) * .5 < bottom),
                        key=lambda mark: mark[1])
        require(len(actual) == len(expected) - 2,
                f'{fixture}: expected {len(expected) - 2} complete PDF side dashes, found {len(actual)}')
        for word, rendered in zip(expected[1:-1], actual, strict=True):
            require(all(abs(a - b) <= TOLERANCE_PT for a, b in zip(word, rendered)),
                    f'{fixture}: leading PDF dash differs: Word {word}, native {rendered}')



def _compare_close_pdf_tiles(word_pdf, native_pdf, fixture, first_page, page_limit=None, *,
                             clipped=False, last_tile=False):
    native_sides = {
        colour: rectangles(native_pdf, ink=tuple(channel / 255 for channel in colour))
        for colour in SIDE_INKS
    }
    compared = 0
    with pymupdf.open(word_pdf) as document:
        last_page = len(document) if page_limit is None else min(len(document), page_limit)
        for page_index in range(first_page, last_page):
            mode = None if last_tile else clipped
            for colour, tiles in _pdf_side_tiles(document, document[page_index], clipped=mode).items():
                if last_tile and tiles:
                    tail = max(tiles, key=lambda entry: entry[0][1])
                    left, top, right, bottom = tail[0]
                    height = bottom - top
                    period = 5 * (right - left)
                    tiles = [tail] if 2 * TOLERANCE_PT <= height < period - .07 else []
                for (left, tile_top, right, tile_bottom), marks in tiles:
                    actual = [
                        (top, bottom)
                        for x0, top, x1, bottom in native_sides[colour][page_index]
                        if abs(x0 - left) <= TOLERANCE_PT and abs(x1 - right) <= TOLERANCE_PT
                        and top < tile_bottom and tile_top < bottom
                    ]
                    cuts = sorted({tile_top, tile_bottom, *(y for _, top, _, bottom in marks for y in (top, bottom))})
                    for first, last in zip(cuts, cuts[1:]):
                        low, high = first + TOLERANCE_PT, last - TOLERANCE_PT
                        if low > high:
                            continue
                        middle = (low + high) / 2
                        word_ink = any(top <= middle <= bottom for _, top, _, bottom in marks)
                        for sample in range(5):
                            y = low + (high - low) * sample / 4
                            native_ink = any(top <= y <= bottom for top, bottom in actual)
                            require(native_ink == word_ink,
                                    f'{fixture}: page {page_index + 1} PDF tile differs at {y:.3f}pt')
                            compared += 1
    return compared


def compare_close_resumed_pdf(word_pdf, native_pdf, fixture, *, first_page=1):
    compared = _compare_close_pdf_tiles(word_pdf, native_pdf, fixture, first_page)
    require(compared, f'{fixture}: no complete PDF side tiles')


def compare_close_leading_tail_pdf(word_pdf, native_pdf, fixture):
    compared = _compare_close_pdf_tiles(word_pdf, native_pdf, fixture, 0, 1)
    require(compared, f'{fixture}: no complete leading PDF side tiles')
    _compare_close_pdf_tiles(word_pdf, native_pdf, fixture, 0, 1, clipped=True)


def compare_close_closing_tail_pdf(word_pdf, native_pdf, fixture):
    with pymupdf.open(word_pdf) as document:
        for page in reversed(range(1, len(document))):
            if any(_pdf_side_tiles(document, document[page], clipped=None).values()):
                break
        else:
            require(False, f'{fixture}: no resumed PDF side tiles')
    _compare_close_pdf_tiles(word_pdf, native_pdf, fixture, page, page + 1, last_tile=True)
