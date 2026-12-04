"""Generate Windows Word probes for one-sided tight and through contours."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_rotated_picture_cases import set_page_offset
from generate_windows_script_cases import write


def contour_side_variants():
    for wrap, side, x, mode in product(('tight', 'through'), ('left', 'right', 'largest'),
                                       (96, 235), (14, 15)):
        name = f'word-windows-edge-contour-wrap-side-{wrap}-{side}-x{x}-compat{mode}'
        yield name, wrap, side, x, mode, 30
    for side, x, angle in product(('left', 'right', 'largest'), (190, 205, 220, 250), (30, 90)):
        name = f'word-windows-edge-contour-lane-{side}-x{x}-deg{angle}'
        yield name, 'through', side, x, 15, angle


def generate_contour_side_cases(output, fixtures=FIXTURES):
    for name, wrap, side, x, mode, angle in contour_side_variants():
        seed = f'word-windows-edge-rotated-contour-{wrap}-compat{mode}-deg{angle}'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'(<wp:wrap(?:Tight|Through)\b[^>]*\bwrapText=")bothSides',
            rf'\g<1>{side}', xml,
        )
        assert count == 1
        parts['word/document.xml'] = set_page_offset(xml, 'H', x).encode()
        write(output / f'{name}.docx', parts)
        yield name


def legacy_contour_edge_variants():
    for distance in (1170, 1180, 1190, 1195, 1200, 1205, 1210, 1220, 1230, 1240):
        yield f'word-windows-edge-legacy-contour-left{distance}', distance


def generate_legacy_contour_edges(output, fixtures=FIXTURES):
    seed = 'word-windows-edge-contour-wrap-side-through-left-x96-compat14'
    for name, left in legacy_contour_edge_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'(<wp:anchor[^>]*distL=")[0-9]+', rf'\g<1>{left * 127}', xml,
        )
        assert count == 1
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
