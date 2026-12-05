import re

from generate_windows_fixed_float_flow_cases import DRAWING_RUN
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write


def paper_edge_variants():
    for edge, axis, offsets in (
        ('left', 'H', (-34, -42, -48)),
        ('right', 'H', (604, 612, 618)),
        ('top', 'V', (-34, -42, -48)),
        ('bottom', 'V', (784, 792, 798)),
    ):
        for position, offset in zip(('partial', 'touch', 'beyond'), offsets):
            name = f'word-windows-raster-paper-edge-{edge}-{position}'
            yield name, axis, offset


def paper_edge_controls():
    return (
        case for case in paper_edge_variants()
        if not case[0].endswith('-touch') or case[0].endswith('-bottom-touch')
    )


def paper_edge_contacts():
    return (
        case for case in paper_edge_variants()
        if case[0].endswith('-touch') and not case[0].endswith('-bottom-touch')
    )


def generate_raster_paper_edges(output, cases, fixtures=FIXTURES):
    seed = 'word-windows-edge-picture-overlap-none-fixed-first-page-flags11'
    for name, axis, offset in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        drawings = list(re.finditer(DRAWING_RUN, xml))
        assert len(drawings) == 2, name
        picture = drawings[1]
        updated = set_offset(axis, 'page', offset, picture[0])
        parts['word/document.xml'] = (xml[:picture.start()] + updated + xml[picture.end():]).encode()
        write(output / (name + '.docx'), parts)
        yield name
