"""Generate Word fixtures for distances above and below a one-sided contour."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def contour_distance_variants():
    distances = ((0, 0), (12, 0), (0, 12), (12, 12), (18, 6), (6, 18))
    for mode, (top, bottom) in product((14, 15), distances):
        name = f'word-windows-edge-contour-distance-top{top}-bottom{bottom}-compat{mode}'
        yield name, mode, top, bottom


def generate_contour_distance_cases(output, fixtures=FIXTURES):
    for name, mode, top, bottom in contour_distance_variants():
        seed = f'word-windows-edge-contour-wrap-side-through-left-x96-compat{mode}'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'(<wp:anchor[^>]*distT=")[0-9]+(" distB=")[0-9]+',
            rf'\g<1>{top * 12700}\g<2>{bottom * 12700}', xml,
        )
        assert count == 1
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
