"""Generate Word fixtures for floating pictures with rotated wrap contours."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_rotated_picture_cases import set_page_offset, set_rotation
from generate_windows_script_cases import write


def rotated_contour_variants():
    for wrap, mode, alteration in product(
        ('tight', 'through'), (14, 15), ('deg0', 'deg30', 'deg90', 'deg180', 'flipv'),
    ):
        seed = f'word-windows-edge-concave-picture-{wrap}-opening-top-narrow0'
        if mode == 15:
            seed += '-compat15'
        yield f'word-windows-edge-rotated-contour-{wrap}-compat{mode}-{alteration}', seed, alteration


def generate_rotated_contours(output, fixtures=FIXTURES):
    for name, seed, alteration in rotated_contour_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml = set_page_offset(set_page_offset(xml, 'H', 96), 'V', 150)
        angle = int(alteration[3:]) * 10 if alteration.startswith('deg') else 0
        flip = 'V' if alteration == 'flipv' else None
        parts['word/document.xml'] = set_rotation(xml, angle, flip).encode()
        write(output / f'{name}.docx', parts)
        yield name
