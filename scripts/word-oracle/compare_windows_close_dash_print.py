"""Compare close-dash paragraph sides with Word's original print-layout masks."""
from itertools import groupby
import json
from struct import unpack_from
from zipfile import ZipFile

from check_platform_coordinates import require
from compare_windows_borders import intersect, rectangles, uncovered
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
