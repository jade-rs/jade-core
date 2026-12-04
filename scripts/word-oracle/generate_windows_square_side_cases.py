"""Generate Windows Word controls for square pictures with one-sided text wrap."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_rotated_picture_cases import set_page_offset
from generate_windows_script_cases import write


SEED = 'word-windows-edge-rotated-picture-square-deg0-bare'
COMPATIBILITY = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'


def square_side_variants():
    for side, x, mode in product(('left', 'right', 'largest'), (70, 252, 253, 410), (14, 15)):
        yield f'word-windows-edge-square-wrap-side-{side}-x{x}-compat{mode}', side, x, mode, False
    for side, gap, mode in product(('left', 'right'), (0, 17, 18, 22, 36, 44, 50), (12, 14, 15)):
        x = 72 + gap if side == 'left' else 432 - gap
        prefix = f'word-windows-edge-square-side-width-{side}-gap{gap}'
        yield f'{prefix}-long-compat{mode}', side, x, mode, False
        if mode == 15:
            yield f'{prefix}-short-compat{mode}', side, x, mode, True


def generate_square_side_cases(output, fixtures=FIXTURES):
    for name, side, x, mode, short_text in square_side_variants():
        parts = read_seed(fixtures, SEED)
        xml = parts['word/document.xml'].decode()
        wrap = '<wp:wrapSquare wrapText="bothSides"/>'
        assert xml.count(wrap) == 1
        xml = set_page_offset(xml, 'H', x).replace(wrap, f'<wp:wrapSquare wrapText="{side}"/>')
        if short_text:
            xml = xml.replace('Following paragraph ', 'Go ')
        parts['word/document.xml'] = xml.encode()
        if mode != 14:
            settings = parts['word/settings.xml']
            assert settings.count(COMPATIBILITY) == 1
            parts['word/settings.xml'] = settings.replace(
                COMPATIBILITY, COMPATIBILITY.replace(b'="14"', f'="{mode}"'.encode()),
            )
        write(output / f'{name}.docx', parts)
        yield name
