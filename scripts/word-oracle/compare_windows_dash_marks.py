"""Compare the individual marks of an isolated Windows Word dashed rule."""
import math
import re
from itertools import groupby

import pymupdf

from compare_windows_borders import TOLERANCE_PT, matches_ink, rect, uncovered

DASH_INK = tuple(component / 255 for component in (237, 125, 49))
DASH_ARRAY = re.compile(r'\[\s*((?:\d*\.?\d+\s+)*\d*\.?\d+)\s*\]\s+0')


def filled_marks(items):
    """Recover the rectangular outlines used for buffered PDF dash marks."""
    outline = []

    def closed_rectangle(points):
        if points[0] == points[-1]:
            points = points[:-1]
        left, top = map(min, zip(*points))
        right, bottom = map(max, zip(*points))
        # An endpoint exactly at the start of the next dash can leave a
        # degenerate fill contour. It has no painted area.
        if right == left or bottom == top:
            return
        if (set(points) != {(left, top), (left, bottom), (right, top), (right, bottom)}
                or len(points) != 4
                or any((a[0] == b[0]) == (a[1] == b[1])
                       for a, b in zip(points, points[1:] + points[:1]))):
            raise ValueError('Expected a rectangular dash outline')
        yield left, top, right, bottom

    for item in items:
        if item[0] == 're':
            if outline:
                yield from closed_rectangle(outline)
                outline = []
            yield rect(item[1])
        elif item[0] == 'l':
            start, end = (tuple(point) for point in item[1:])
            if outline and outline[-1] != start:
                yield from closed_rectangle(outline)
                outline = []
            if not outline:
                outline.append(start)
            outline.append(end)
        else:
            raise ValueError('Unsupported dash outline')
    if outline:
        yield from closed_rectangle(outline)


def stroked_marks(drawing, vertical):
    pattern = DASH_ARRAY.fullmatch(drawing['dashes'])
    if not pattern or drawing['stroke_opacity'] != 1 or tuple(drawing['lineCap']) != (0, 0, 0):
        raise ValueError('Expected a butt-capped stroke with a dash array and zero phase')
    lengths = [float(value) for value in pattern[1].split()]
    if len(lengths) % 2:
        raise ValueError('Expected alternating mark and gap lengths')
    width = drawing['width']
    if not all(math.isfinite(value) and value > 0 for value in (*lengths, width)):
        raise ValueError('Printed dash widths and periods must be positive')
    for item in drawing['items']:
        if item[0] != 'l':
            raise ValueError('Expected a separate dashed line')
        first, last = item[1:]
        start, end = (first.y, last.y) if vertical else (first.x, last.x)
        across, across_end = (first.x, last.x) if vertical else (first.y, last.y)
        if abs(across_end - across) > 1e-6:
            raise ValueError('Expected an axis-aligned dashed line')
        period = sum(lengths)
        direction = 1 if end > start else -1
        distance = abs(end - start)
        for offset in range(math.ceil(distance / period)):
            edge = offset * period
            for mark, gap in zip(lengths[::2], lengths[1::2], strict=True):
                if edge >= distance - 1e-7:
                    break
                low, high = sorted((start + direction * edge,
                                    start + direction * min(edge + mark, distance)))
                half = width * .5
                yield (across-half, low, across+half, high) if vertical else (
                    low, across-half, high, across+half)
                edge += mark + gap


def axis_aligned_dash_rectangles(drawing):
    for item in drawing['items']:
        if item[0] != 'l':
            raise ValueError('Expected a separate dashed line')
        a, b = item[1:]
        yield from stroked_marks(dict(drawing, items=[item]), vertical=abs(a.x - b.x) < 1e-6)


def marks(pdf, *, vertical, ink=DASH_INK):
    with pymupdf.open(pdf) as document:
        if len(document) != 1 or document[0].get_images():
            raise ValueError('Expected a one-page vector dash reference')
        painted = []
        for drawing in document[0].get_drawings():
            if matches_ink(drawing.get('color'), ink):
                painted.extend(stroked_marks(drawing, vertical))
            if matches_ink(drawing.get('fill'), ink):
                if drawing['fill_opacity'] != 1:
                    raise ValueError('Expected opaque dash marks')
                painted.extend(filled_marks(drawing['items']))
    return sorted(painted, key=lambda mark: mark[1 if vertical else 0])


def compare_dash_marks(word_pdf, native_pdf, fixture, *, ink=DASH_INK):
    vertical = '-left-' in fixture
    axis = 1 if vertical else 0

    def comparable(pdf):
        result = marks(pdf, vertical=vertical, ink=ink)
        # Rounding the endpoint may add a partial mark shorter than the
        # comparison tolerance. Only omit it at the ends of the stroke.
        if len(result) > 1 and result[0][axis+2] - result[0][axis] <= TOLERANCE_PT:
            result = result[1:]
        if len(result) > 1 and result[-1][axis+2] - result[-1][axis] <= TOLERANCE_PT:
            result = result[:-1]
        return result

    word, rendered = comparable(word_pdf), comparable(native_pdf)
    if not word or len(word) != len(rendered):
        raise ValueError(f'{fixture}: Word has {len(word)} dash marks and JADE-CORE has {len(rendered)}')
    for index, (a, b) in enumerate(zip(word, rendered), 1):
        if any(abs(x-y) > TOLERANCE_PT for x, y in zip(a, b)):
            raise ValueError(f'{fixture}: dash mark {index} differs: Word {a}, JADE-CORE {b}')


def tiled_marks(pdf, ink):
    """Project the marked columns of Word's horizontal PDF image tiles."""
    rgb = tuple(round(value * 255) for value in ink)
    with pymupdf.open(pdf) as document:
        if len(document) != 1:
            raise ValueError('Expected one page of tiled marks')
        page = document[0]
        masks = {image[0]: image[1] for image in page.get_images(full=True)}
        runs = {}
        painted = []
        for item in page.get_image_info(xrefs=True):
            xref = item['xref']
            if not masks.get(xref) or item['transform'][1:3] != (0.0, 0.0):
                raise ValueError('Expected axis-aligned marks with a soft mask')
            if xref not in runs:
                mask = pymupdf.Pixmap(document, masks[xref])
                image = pymupdf.Pixmap(document, xref)
                if mask.n != 1 or image.n != 3 or mask.width != image.width or mask.height != image.height:
                    raise ValueError('Unexpected dash tile colour or mask shape')
                samples = mask.samples
                rows = {samples[y * mask.stride:y * mask.stride + mask.width] for y in range(mask.height)}
                if len(rows) != 1:
                    raise ValueError('The mark must occupy complete columns of its tile')
                columns = rows.pop()
                if any(value not in (0, 255) for value in columns):
                    raise ValueError('Expected a binary coverage mask')
                if any(image.pixel(x, y) != rgb for x, alpha in enumerate(columns) if alpha
                       for y in range(image.height)):
                    raise ValueError('Unexpected colour in a painted dash tile')
                spans = []
                offset = 0
                for alpha, group in groupby(columns):
                    length = len(list(group))
                    if alpha:
                        spans.append((offset, offset + length))
                    offset += length
                runs[xref] = spans
            x0, y0, x1, y1 = rect(item['bbox'])
            pixel_width = (x1 - x0) / item['width']
            painted.extend((x0 + start * pixel_width, y0, x0 + end * pixel_width, y1)
                           for start, end in runs[xref])
    return sorted(painted)


def compare_tiled_dash_marks(word_pdf, native_pdf, fixture, *, ink):
    def without_short_ends(items):
        if len(items) > 1 and items[0][2] - items[0][0] <= TOLERANCE_PT:
            items = items[1:]
        if len(items) > 1 and items[-1][2] - items[-1][0] <= TOLERANCE_PT:
            items = items[:-1]
        return items

    word = without_short_ends(tiled_marks(word_pdf, ink))
    native = without_short_ends(marks(native_pdf, vertical=False, ink=ink))
    if not word or not native:
        raise ValueError(f'{fixture}: missing dash marks')
    missing, extra = uncovered(word, native), uncovered(native, word)
    if missing or extra:
        raise ValueError(f'{fixture}: tiled dash marks differ: missing {missing[:2]}, extra {extra[:2]}')
