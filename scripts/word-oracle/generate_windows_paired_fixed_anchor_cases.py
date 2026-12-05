import re
from itertools import product

from generate_windows_fixed_float_flow_cases import DRAWING_RUN
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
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
