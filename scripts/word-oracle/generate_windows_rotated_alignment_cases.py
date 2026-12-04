"""Generate floating-picture alignment cases measured in Word for Windows."""
from itertools import product
import re
from typing import NamedTuple

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_rotated_picture_cases import set_rotation
from generate_windows_script_cases import write


class AlignmentCase(NamedTuple):
    name: str
    seed: str
    positions: tuple[tuple[str, str, str], ...]
    rotation_tenths: int = 0
    compatibility: int = 14
    asymmetric_extent: bool = False


def picture_seed(wrap, angle, extent='bare'):
    return f'word-windows-edge-rotated-picture-{wrap}-deg{angle}-{extent}'


def rotated_alignment_variants():
    for angle, align, mode in product((0, 30, 90), ('left', 'center', 'right'), (14, 15)):
        name = f'word-windows-edge-aligned-rotated-picture-{align}-deg{angle}-compat{mode}'
        yield AlignmentCase(name, picture_seed('square', angle), (('H', 'margin', align),),
                            compatibility=mode)

    for wrap, align, angle in product(('none', 'square'), ('top', 'center', 'bottom'), (0, 30, 90)):
        name = f'word-windows-edge-aligned-axis-{wrap}-v-{align}-deg{angle}-bare'
        yield AlignmentCase(name, picture_seed(wrap, angle), (('V', 'margin', align),))
    for wrap, (label, angle) in product(
        ('none', 'square', 'top-bottom'), (('44p9', 449), ('45', 450), ('89', 890)),
    ):
        name = f'word-windows-edge-aligned-axis-{wrap}-h-left-deg{label}-bare'
        yield AlignmentCase(name, picture_seed(wrap, 0), (('H', 'margin', 'left'),),
                            rotation_tenths=angle)
    for wrap, (axis, align) in product(
        ('square', 'top-bottom'), (('H', 'right'), ('V', 'bottom')),
    ):
        name = f'word-windows-edge-aligned-axis-{wrap}-{axis.lower()}-{align}-deg90-extra'
        yield AlignmentCase(name, picture_seed(wrap, 90, 'extra'), ((axis, 'margin', align),))

    alignments = (('H', 'left'), ('H', 'center'), ('H', 'right'),
                  ('V', 'top'), ('V', 'center'), ('V', 'bottom'))
    for wrap, (axis, align), angle in product(('none', 'square'), alignments, (0, 90)):
        name = f'word-windows-edge-aligned-frame-{wrap}-margin-{axis.lower()}-{align}-deg{angle}'
        yield AlignmentCase(name, picture_seed(wrap, angle),
                            ((axis, 'margin', align),), asymmetric_extent=True)
    for relative, align, angle in product(('line', 'paragraph'), ('top', 'center', 'bottom'), (0, 90)):
        name = f'word-windows-edge-aligned-frame-none-{relative}-v-{align}-deg{angle}'
        yield AlignmentCase(name, picture_seed('none', angle), (('V', relative, align),))

    for angle in (0, 90):
        prefix = 'word-windows-edge-aligned-local'
        yield AlignmentCase(
            f'{prefix}-none-h-page-offset-v-page-offset-deg{angle}',
            picture_seed('none', angle), (), asymmetric_extent=True,
        )
        yield AlignmentCase(
            f'{prefix}-square-h-center-v-margin-center-deg{angle}',
            picture_seed('square', angle), (('H', 'margin', 'center'), ('V', 'margin', 'center')),
            asymmetric_extent=True,
        )
        yield AlignmentCase(
            f'{prefix}-square-h-page-offset-v-margin-bottom-deg{angle}',
            picture_seed('square', angle), (('V', 'margin', 'bottom'),), asymmetric_extent=True,
        )
        for relative, align in product(('line', 'paragraph'), ('top', 'center', 'bottom')):
            yield AlignmentCase(
                f'{prefix}-none-h-center-v-{relative}-{align}-deg{angle}',
                picture_seed('none', angle), (('H', 'margin', 'center'), ('V', relative, align)),
                asymmetric_extent=True,
            )


def generate_rotated_alignment(output, fixtures=FIXTURES):
    for case in rotated_alignment_variants():
        parts = read_seed(fixtures, case.seed)
        xml = parts['word/document.xml'].decode()
        if case.rotation_tenths:
            xml = set_rotation(xml, case.rotation_tenths, None)
        for axis, relative, align in case.positions:
            xml, count = re.subn(
                rf'<wp:position{axis}\b.*?</wp:position{axis}>',
                f'<wp:position{axis} relativeFrom="{relative}"><wp:align>{align}</wp:align></wp:position{axis}>',
                xml,
            )
            assert count == 1
        if case.asymmetric_extent:
            zero = '<wp:effectExtent l="0" t="0" r="0" b="0"/>'
            values = ' '.join(f'{side}="{points * 12700}"'
                              for side, points in zip('ltrb', (6, 9, 18, 24)))
            assert xml.count(zero) == 1
            xml = xml.replace(zero, f'<wp:effectExtent {values}/>')
        if case.compatibility == 15:
            settings = parts['word/settings.xml']
            key = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'
            assert settings.count(key) == 1
            parts['word/settings.xml'] = settings.replace(key, key.replace(b'="14"', b'="15"'))
        parts['word/document.xml'] = xml.encode()
        write(output / f'{case.name}.docx', parts)
        yield case.name
