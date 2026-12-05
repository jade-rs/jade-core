import re
from itertools import product

from generate_windows_fixed_float_flow_cases import DRAWING_RUN
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

def pair_variants():
    for kind, widths, layout in product(
        ('chained', 'collision', 'side-by-side'), ('equal', 'unequal'), ('short', 'tall')
    ):
        height = 196 if kind == 'side-by-side' and layout == 'short' else 238
        seed = f'word-windows-text-page-three-columns-after-column-{widths}-{height}'
        name = f'word-windows-page-break-drawing-pair-{kind}-{widths}-{layout}'
        yield name, seed, kind, layout

def generate_page_break_drawing_pairs(output, fixtures=FIXTURES):
    for name, seed, kind, layout in pair_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        drawings = list(re.finditer(DRAWING_RUN, xml))
        assert len(drawings) == 2, name
        anchor = drawings[1]
        added = anchor[0].replace('id="921"', 'id="923"').replace(
            'relativeHeight="251659264"', 'relativeHeight="251659265"'
        )
        if kind == 'side-by-side':
            added = set_offset('H', 'page', 420, added)
        if kind == 'chained':
            added = set_offset('V', 'page', 128, added)
        if kind == 'collision':
            added = set_offset('V', 'page', 92, added).replace('allowOverlap="1"', 'allowOverlap="0"')
        xml = xml[:anchor.end()] + added + xml[anchor.end():]
        if layout == 'tall':
            assert xml.count('w:h="4760"') == 2, name
            xml = xml.replace('w:h="4760"', 'w:h="5600"')
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name


def anchor_variants(heights=(196, 238)):
    for marker, widths, height in product(
        ('column', 'page', 'column-column'), ('equal', 'unequal'), heights
    ):
        seed = f'word-windows-text-page-three-columns-after-column-{widths}-{height}'
        name = f'word-windows-page-break-drawing-pair-anchor-{marker}-{widths}-{height}'
        yield name, seed, marker

def generate_anchors(output, cases, fixtures):
    for name, seed, marker in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        drawings = list(re.finditer(DRAWING_RUN, xml))
        assert len(drawings) == 2, name
        anchor = drawings[1]
        added = anchor[0].replace('id="921"', 'id="923"').replace(
            'relativeHeight="251659264"', 'relativeHeight="251659265"'
        )
        breaks = ''.join(f'<w:r><w:br w:type="{kind}"/></w:r>' for kind in marker.split('-'))
        parts['word/document.xml'] = (xml[:anchor.end()] + breaks + added + xml[anchor.end():]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def anchor_control_variants():
    return (
        case for case in anchor_variants()
        if case[-1] == 'page' or (case[-1] == 'column' and case[0].endswith('-238'))
    )


def generate_page_break_drawing_anchor_controls(output, fixtures=FIXTURES):
    yield from generate_anchors(output, anchor_control_variants(), fixtures)


def anchor_column_fit_variants():
    return (case for case in anchor_variants() if case[-1] == 'column' and case[0].endswith('-196'))


def anchor_across_page_variants():
    return (case for case in anchor_variants() if case[-1] == 'column-column')


def generate_page_break_drawing_anchor_column_fit(output, fixtures=FIXTURES):
    yield from generate_anchors(output, anchor_column_fit_variants(), fixtures)


def generate_page_break_drawing_anchor_across_page(output, fixtures=FIXTURES):
    yield from generate_anchors(output, anchor_across_page_variants(), fixtures)


def generate_page_break_drawing_anchor_short_pages(output, fixtures=FIXTURES):
    yield from generate_anchors(output, anchor_variants((182,)), fixtures)
