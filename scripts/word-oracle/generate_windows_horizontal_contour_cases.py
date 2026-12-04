"""Generate Windows Word probes for horizontal picture-contour distances."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def horizontal_contour_variants():
    distances = ((0, 0), (0, 24), (24, 0), (6, 18))
    for (side, x), mode, (left, right) in product(
        (('left', 96), ('right', 235), ('largest', 235)), (14, 15), distances,
    ):
        name = f'word-windows-edge-contour-distance-{side}-l{left}-r{right}-compat{mode}'
        yield name, side, x, mode, left, right


def generate_horizontal_contour_cases(output, fixtures=FIXTURES):
    for name, side, x, mode, left, right in horizontal_contour_variants():
        seed = f'word-windows-edge-contour-wrap-side-through-{side}-x{x}-compat{mode}'
        parts = read_seed(fixtures, seed)
        xml, count = re.subn(
            rb'(<wp:anchor[^>]*distL=")[0-9]+(" distR=")[0-9]+',
            rb'\g<1>%d\g<2>%d' % (left * 12700, right * 12700),
            parts['word/document.xml'],
        )
        assert count == 1
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name
