import re
from fractions import Fraction
from itertools import product

from generate_windows_fixed_float_flow_cases import DRAWING_RUN
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

def boundary_variants():
    for marker, height in product(('column', 'page', 'column-column'), (186, 194, 204)):
        seed = f'word-windows-page-break-drawing-pair-anchor-{marker}-equal-182'
        yield f'word-windows-paired-fixed-anchor-height-{marker}-{height}', seed, height, False

def no_overlap_variants():
    for marker, widths in product(('column', 'page', 'column-column'), ('equal', 'unequal')):
        seed = f'word-windows-page-break-drawing-pair-anchor-{marker}-{widths}-182'
        yield f'word-windows-paired-fixed-anchor-no-overlap-{marker}-{widths}', seed, 182, True

def generate(output, variants, fixtures=FIXTURES):
    for name, seed, height, disallow_overlap in variants:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        assert xml.count('w:h="3640"') == 2, name
        xml = xml.replace('w:h="3640"',f'w:h="{height*20}"')
        if disallow_overlap:
            xml = without_drawing_overlap(xml, name, 2, 3)
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name

def height_control_variants():
    return (case for case in boundary_variants() if case[2] != 186)


def generate_paired_fixed_anchor_height_controls(output, fixtures=FIXTURES):
    yield from generate(output, height_control_variants(), fixtures)


def paper_edge_variants():
    return (case for case in boundary_variants() if case[2] == 186)


def generate_paired_fixed_anchor_paper_edge(output, fixtures=FIXTURES):
    yield from generate(output, paper_edge_variants(), fixtures)


def without_drawing_overlap(xml, name, start, end):
    drawings = list(re.finditer(DRAWING_RUN, xml))
    assert len(drawings) == 3, name
    for drawing in reversed(drawings[start:end]):
        assert drawing[0].count('allowOverlap="1"') == 1, name
        changed = drawing[0].replace('allowOverlap="1"', 'allowOverlap="0"')
        xml = xml[:drawing.start()] + changed + xml[drawing.end():]
    return xml


def generate_paired_fixed_anchor_no_overlap(output, fixtures=FIXTURES):
    yield from generate(output, no_overlap_variants(), fixtures)


def overlap_neighbor_variants():
    for marker, height in product(('column', 'page', 'column-column'), (196, 238)):
        name = f'word-windows-paired-fixed-anchor-no-overlap-{marker}-equal-{height}'
        seed = f'word-windows-page-break-drawing-pair-anchor-{marker}-equal-{height}'
        yield name, seed


def generate_paired_fixed_anchor_overlap_neighbors(output, fixtures=FIXTURES):
    for name, seed in overlap_neighbor_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        parts['word/document.xml'] = without_drawing_overlap(xml, name, 2, 3).encode()
        write(output / (name + '.docx'), parts)
        yield name


def overlap_order_variants():
    for marker, flag in product(('column', 'page', 'column-column'), ('first', 'both')):
        name = f'word-windows-paired-fixed-anchor-overlap-order-{marker}-{flag}'
        seed = f'word-windows-page-break-drawing-pair-anchor-{marker}-equal-196'
        yield name, seed, 2 if flag == 'first' else 3


def generate_paired_fixed_anchor_overlap_order(output, fixtures=FIXTURES):
    for name, seed, end in overlap_order_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        parts['word/document.xml'] = without_drawing_overlap(xml, name, 1, end).encode()
        write(output / (name + '.docx'), parts)
        yield name

def horizontal_reference_variants(markers=('column', 'page', 'column-column'), heights=(182, 196)):
    for marker, reference, height in product(markers, ('page', 'margin'), heights):
        stem = f'word-windows-paired-fixed-anchor-no-overlap-{marker}-equal'
        seed = stem if height == 182 else f'{stem}-196'
        name = f'word-windows-paired-fixed-anchor-{marker}-horizontal-{reference}-{height}'
        yield name, seed, reference, 80 if reference == 'page' else 20, height


def horizontal_boundary_variants():
    return horizontal_reference_variants(('column',), (194, 195, 204))


def horizontal_span_variants():
    seed = 'word-windows-paired-fixed-anchor-no-overlap-page-equal'
    for offset in (180, 188, 195, 213, 226):
        name = f'word-windows-paired-fixed-anchor-page-horizontal-span-{offset}'
        yield name, seed, 'page', offset, 182


def horizontal_unequal_variants():
    for marker, height in product(('column', 'page', 'column-column'), (182, 196)):
        seed = f'word-windows-page-break-drawing-pair-anchor-{marker}-unequal-{height}'
        for reference in ('page', 'margin'):
            name = f'word-windows-paired-fixed-anchor-{marker}-horizontal-{reference}-unequal-{height}'
            yield name, seed, reference, 80 if reference == 'page' else 20, height


def horizontal_contact_variants(offsets=(171, 172, 173, 219, 221)):
    seed = 'word-windows-paired-fixed-anchor-no-overlap-page-equal'
    for offset in offsets:
        name = f'word-windows-paired-fixed-anchor-page-horizontal-contact-{offset}'
        yield name, seed, 'page', offset, 182


def horizontal_precision_variants():
    seed = 'word-windows-paired-fixed-anchor-no-overlap-page-equal'
    for reference, delta in product(('page', 'margin'), (-635, -318, -127, 127, 318, 635)):
        direction = 'left' if delta < 0 else 'right'
        name = f'word-windows-paired-fixed-anchor-horizontal-{reference}-contact-{direction}-{abs(delta)}emu'
        base = 220 if reference == 'page' else 160
        yield name, seed, reference, base + Fraction(delta, 12700), 182


def horizontal_emu_variants():
    seed = 'word-windows-paired-fixed-anchor-no-overlap-page-equal'
    for reference, delta in product(('page', 'margin'), (-1, 0, 1)):
        if reference == 'page' and delta == 0:
            continue
        tag = ('one-before', 'exact', 'one-after')[delta + 1]
        name = f'word-windows-paired-fixed-anchor-horizontal-{reference}-contact-{tag}'
        base = 220 if reference == 'page' else 160
        yield name, seed, reference, base + Fraction(delta, 12700), 182


def generate_paired_fixed_anchor_horizontal_references(output, cases, fixtures=FIXTURES):
    for name, seed, reference, offset, height in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        if height not in (182, 196):
            assert xml.count('w:h="3920"') == 2, name
            xml = xml.replace('w:h="3920"', f'w:h="{height*20}"')
        drawings = list(re.finditer(DRAWING_RUN, xml))
        assert len(drawings) == 3, name
        picture = drawings[-1]
        updated = set_offset('H', reference, offset, picture[0])
        updated = updated.replace('allowOverlap="1"', 'allowOverlap="0"')
        parts['word/document.xml'] = (xml[:picture.start()] + updated + xml[picture.end():]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def mixed_anchor_run_variants():
    for marker, height, form in product(
        ('column', 'page', 'column-column'), (182, 196), ('suffix', 'whole')
    ):
        seed = f'word-windows-paired-fixed-anchor-{marker}-horizontal-page-{height}'
        name = f'word-windows-paired-fixed-anchor-{marker}-mixed-run-{form}-{height}'
        yield name, seed, form


def generate_paired_fixed_anchor_mixed_runs(output, fixtures=FIXTURES):
    text_run = re.compile(r'<w:r>(<w:rPr>.*?</w:rPr>)(<w:t>Paint order sample line 2</w:t>)</w:r>')
    for name, seed, form in mixed_anchor_run_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        drawings = list(re.finditer(DRAWING_RUN, xml))
        assert len(drawings) == 3, name
        last = drawings[-1]
        tail = text_run.match(xml, last.end())
        assert tail is not None, name
        first = last if form == 'suffix' else drawings[-2]
        bodies = re.findall(r'<w:r>(.*?)</w:r>', xml[first.start():last.end()])
        assert len(bodies) in (1, 3, 4), name
        shared_run = '<w:r>' + tail[1] + ''.join(bodies) + tail[2] + '</w:r>'
        parts['word/document.xml'] = (xml[:first.start()] + shared_run + xml[tail.end():]).encode()
        write(output / (name + '.docx'), parts)
        yield name
