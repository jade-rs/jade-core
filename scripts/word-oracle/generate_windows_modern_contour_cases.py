"""Generate Windows Word contour controls in compatibility mode 15."""

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def modern_contour_variants():
    for suffix in ('tight-i-8p9pt', 'tight-i-9pt', 'tight-30pt',
                   'through-8pt', 'through-9pt', 'through-30pt'):
        seed = 'word-windows-edge-contour-side-gap-' + suffix
        yield seed + '-compat15', seed, False
    for wrap in ('tight', 'through'):
        seed = f'word-windows-edge-concave-picture-{wrap}-opening-top-narrow0'
        yield seed + '-compat15', seed, False
        for top in (0, 24):
            for bottom in (0, 24):
                seed = f'word-windows-edge-contour-distance-{wrap}-top{top}-bottom{bottom}'
                yield seed + '-compat15', seed, False
        seed = f'word-windows-edge-contour-side-gap-{wrap}-18pt'
        yield seed + '-compat15', seed, False
        yield f'word-windows-edge-contour-side-gap-{wrap}-17p9pt-compat15', seed, True


def generate_modern_contour_pictures(output, fixtures=FIXTURES):
    for name, seed, below_threshold in modern_contour_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/settings.xml']
        mode = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'
        assert xml.count(mode) == 1
        parts['word/settings.xml'] = xml.replace(mode, mode.replace(b'="14"', b'="15"'))
        if below_threshold:
            xml = parts['word/document.xml']
            assert xml.count(b'<wp:posOffset>1143000</wp:posOffset>') == 1
            parts['word/document.xml'] = xml.replace(
                b'<wp:posOffset>1143000</wp:posOffset>', b'<wp:posOffset>1141730</wp:posOffset>',
            )
        write(output / f'{name}.docx', parts)
        yield name
