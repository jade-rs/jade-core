"""Verify the visible glyph copies and searchable text of char-effects.docx."""

from collections import Counter, defaultdict
from math import isfinite
from xml.etree import ElementTree

import pymupdf
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.transformPen import TransformPen
from fontTools.svgLib.path import parse_path

from check_platform_coordinates import require
from check_windows_graphic_text import TOLERANCE_PT, compare_outlines


SVG = '{http://www.w3.org/2000/svg}'
HREF = '{http://www.w3.org/1999/xlink}href'
TEXT = ('Shadowed textOutlined textEmbossed textImprinted text'
        'Visible tailBaseRaisedBaseLowered')
# The fixed bands separate the pinned fixture's paragraphs. They do not shift
# their contents; comparisons use the four measured edges in page coordinates.
ROW_ENDS_PT = (80, 102, 125, 152, 189)


def filled_glyph_bounds(page):
    # MuPDF expands the PDF font outlines and the direct fills in the same
    # coordinate system. Exclude clip definitions and unpainted text uses.
    svg = ElementTree.fromstring(page.get_svg_image(text_as_path=True))
    definitions = svg.find(SVG + 'defs')
    curves = {shape.get('id'): shape.get('d') for shape in definitions
              if shape.tag == SVG + 'path'}
    rows = defaultdict(list)
    for child in svg:
        if child is definitions:
            continue
        for item in child.iter():
            if item.tag == SVG + 'use':
                curve = curves[item.get(HREF)[1:]]
            elif item.tag == SVG + 'path' and item.get('stroke') is None:
                curve = item.get('d')
            else:
                require(item.tag == SVG + 'g' or item.tag == SVG + 'path',
                        'Unexpected character-effect SVG paint')
                require(item.tag != SVG + 'g' or set(item.attrib) <= {'clip-path'},
                        'Unsupported character-effect SVG group')
                continue
            color = item.get('fill', '#000000')
            if not curve or color == 'none':
                continue
            require(float(item.get('fill-opacity', '1')) == 1,
                    'Unexpected glyph fill opacity')
            transform = item.get('transform', 'matrix(1,0,0,1,0,0)')
            require(transform.startswith('matrix(') and transform.endswith(')'),
                    'Unsupported character-effect SVG transform')
            matrix = tuple(map(float, transform[7:-1].split(',')))
            pen = BoundsPen(None)
            parse_path(curve, TransformPen(pen, matrix))
            if pen.bounds is None:
                continue
            left, top, right, bottom = pen.bounds
            require(all(map(isfinite, pen.bounds)), 'Nonfinite character-effect bounds')
            if left >= right or top >= bottom:
                continue
            # The generated PDF paints the page background before its glyphs.
            if (not rows and color == '#ffffff' and left <= 0 and top <= 0
                    and right >= page.rect.width and bottom >= page.rect.height):
                continue
            row = next((i for i, end in enumerate(ROW_ENDS_PT) if bottom < end), None)
            require(row is not None, 'Unexpected ink below the character-effect specimen')
            rows[row, color].append(pen.bounds)
    return rows


def outline_strokes(page):
    return sorted((dict(path, page=1) for path in page.get_drawings() if path['type'] == 's'),
                  key=lambda path: path['rect'].x0)


def compare_character_effects(word, jade, layout):
    expected = ''.join(TEXT.split())
    require(''.join(text for _, text, _, _ in layout['glyphs'] if not text.isspace()) == expected,
            'Character-effect layout text changed')
    with pymupdf.open(word) as reference, pymupdf.open(jade) as actual:
        require(len(reference) == len(actual) == 1, 'Character-effect page count changed')
        word_page, jade_page = reference[0], actual[0]
        searchable = [chr(char[0]) for span in jade_page.get_texttrace() for char in span['chars']
                      if not chr(char[0]).isspace()]
        require(Counter(searchable) == Counter(expected), 'Character-effect searchable text changed')
        word_strokes = outline_strokes(word_page)
        compare_outlines(word_strokes, outline_strokes(jade_page))
        word_bounds, jade_bounds = map(filled_glyph_bounds, (word_page, jade_page))
        require(word_bounds.keys() == jade_bounds.keys(), 'Character-effect fill layers changed')
        for row, color in word_bounds:
            word_layer = sorted(word_bounds[row, color])
            jade_layer = sorted(jade_bounds[row, color])
            label = f'Character effects row {row + 1}, fill {color}'
            require(len(word_layer) == len(jade_layer), f'{label}: glyph copy count changed')
            for index, (reference_bounds, actual_bounds) in enumerate(zip(word_layer, jade_layer)):
                require(all(abs(ref - out) <= TOLERANCE_PT
                            for ref, out in zip(reference_bounds, actual_bounds)),
                        f'{label}: glyph {index + 1} boundary differs by more than {TOLERANCE_PT} pt')
        return {'filled_glyphs': sum(map(len, word_bounds.values())),
                'outline_strokes': len(word_strokes), 'searchable_glyphs': len(searchable)}
