"""Generate Windows Word text box clipping and stale-autofit controls."""

from pathlib import Path
import re
from zipfile import ZipFile

import generate_textbox_autofit_case as textbox
from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write
from generate_windows_textbox_autofit_cases import TOP_BOTTOM, run, story

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-textbox-clipping-'
CASES = (
    ('roundrect-autofit-stale', 'roundRect', True, 18),
    ('roundrect-fixed-18', 'roundRect', False, 18),
    ('roundrect-fixed-30', 'roundRect', False, 30),
    ('rectangle-fixed-18', 'rect', False, 18),
    ('rectangle-fixed-30', 'rect', False, 30),
    ('triangle-fixed-48', 'triangle', False, 48),
    ('ellipse-fixed-38', 'ellipse', False, 38),
)


def generate(fixtures, seed=ROOT / 'public/fixtures/blank.docx'):
    with ZipFile(seed) as archive:
        original = {name: archive.read(name) for name in archive.namelist() if not name.endswith('/')}
    source = original['word/document.xml'].decode()
    settings = original['word/settings.xml'].decode()
    mode_tag = r'(<w:compatSetting[^>]*w:name="compatibilityMode"[^>]*w:val=")\d+(")'
    empty_body = '<w:body><w:p></w:p>'
    if source.count(empty_body) != 1:
        raise ValueError('Expected an empty body in blank.docx')
    text = story(tuple(f'Line {line}' for line in range(1, 5)))
    for mode in MODES:
        new_settings, count = re.subn(mode_tag, lambda m: f'{m[1]}{mode}{m[2]}', settings)
        if count != 1:
            raise ValueError('Expected the mode in blank.docx')
        for label, shape, autofit, height in CASES:
            fit = '<a:spAutoFit/>' if autofit else '<a:noAutofit/>'
            drawing = textbox.drawing(1, 'Box', 914400, round(height * 12700),
                                      fit, TOP_BOTTOM, story=text)
            drawing = drawing.replace('<a:prstGeom prst="rect">', f'<a:prstGeom prst="{shape}">')
            body = f'<w:p>{drawing}{run("Box host")}</w:p><w:p>{run("After the box")}</w:p>'
            parts = dict(original)
            parts['word/document.xml'] = source.replace(empty_body, '<w:body>' + body, 1).encode()
            parts['word/settings.xml'] = new_settings.encode()
            name = f'{PREFIX}{label}-compat{mode}.docx'
            write(fixtures / name, parts)
            yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
