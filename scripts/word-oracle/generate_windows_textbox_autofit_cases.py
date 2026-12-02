"""Generate horizontal Word text boxes with varied source heights and wrapping."""
from pathlib import Path
import re
from zipfile import ZipFile

import generate_textbox_autofit_case as textbox
from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-textbox-autofit-'
AUTOFIT = '<a:spAutoFit/>'
TOP_BOTTOM = '<wp:wrapTopAndBottom/>'
NO_WRAP = '<wp:wrapNone/>'


def run(text):
    props = ('<w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="Arial"/>'
             '<w:sz w:val="24"/><w:szCs w:val="24"/>')
    return f'<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>'


def story(lines, exact=None):
    spacing = (f'<w:pPr><w:spacing w:line="{exact}" w:lineRule="exact"/></w:pPr>'
               if exact else '')
    return ''.join(f'<w:p>{spacing}{run(item)}</w:p>' for item in lines)


def cases():
    regular_story = story(('Header text', 'Second line'))
    for name, height, wrap in (
        ('short', 18, TOP_BOTTOM),
        ('tall', 144, NO_WRAP),
        ('fitted', 35.3, TOP_BOTTOM),
        ('control', 18, NO_WRAP),
    ):
        marker = '<a:noAutofit/>' if name == 'control' else AUTOFIT
        yield name, textbox.drawing(1, 'Box', 914400, round(height * 12700), marker, wrap,
                                    story=regular_story)
    exact_story = story(('First line', 'Second line', 'Third line'), 320)
    yield 'exact', textbox.drawing(1, 'Box', 914400, 228600, AUTOFIT, TOP_BOTTOM, story=exact_story)
    wrapped_story = story(('This longer paragraph wraps inside the box and fills several lines.',
                           'Last line'))
    yield 'soft-wrap', textbox.drawing(1, 'Box', 914400, 228600, AUTOFIT, TOP_BOTTOM,
                                       story=wrapped_story)
    yield 'vml', textbox.vml(72, 18, story=regular_story)


def main():
    output = ROOT / 'public/fixtures'
    with ZipFile(ROOT / 'public/fixtures/blank.docx') as archive:
        data = {name: archive.read(name) for name in archive.namelist() if not name.endswith('/')}
    document = data['word/document.xml'].decode()
    namespaces = ('xmlns:v="urn:schemas-microsoft-com:vml" '
                  'xmlns:o="urn:schemas-microsoft-com:office:office" ')
    document = document.replace('<w:document ', '<w:document ' + namespaces, 1)
    if document.count('<w:body><w:p></w:p>') != 1:
        raise ValueError('Expected the empty body in blank.docx')
    settings = data['word/settings.xml'].decode()
    mode_regex = r'(<w:compatSetting[^>]*w:name="compatibilityMode"[^>]*w:val=")\d+(")'
    for mode in MODES:
        settings_for_mode, matches = re.subn(mode_regex, lambda m: f'{m[1]}{mode}{m[2]}', settings)
        if matches != 1:
            raise ValueError('Expected the seed compatibility setting')
        for name, box in cases():
            body = f'<w:p>{box}{run("Box host")}</w:p><w:p>{run("After the box")}</w:p>'
            parts = dict(data)
            parts['word/document.xml'] = document.replace('<w:body><w:p></w:p>', '<w:body>' + body, 1).encode()
            parts['word/settings.xml'] = settings_for_mode.encode()
            filename = f'{PREFIX}{name}-compat{mode}.docx'
            write(output / filename, parts)


if __name__ == '__main__':
    main()
