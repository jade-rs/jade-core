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
            drawings = list(re.finditer(DRAWING_RUN, xml))
            assert len(drawings) == 3, name
            last = drawings[-1]
            assert last[0].count('allowOverlap="1"') == 1, name
            xml=xml[:last.start()]+last[0].replace('allowOverlap="1"','allowOverlap="0"')+xml[last.end():]
        parts['word/document.xml']=xml.encode()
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
