"""Build Windows Word controls for per-row table justification."""

from pathlib import Path
from zipfile import ZipFile
import re

from generate_windows_script_cases import write
from generate_windows_textbox_autofit_cases import run

ROOT = Path(__file__).resolve().parents[2]
ROW_PREFIX = 'word-windows-edge-row-justification-'
FLAG_PREFIX = 'word-windows-edge-row-flags-'
MARGIN_PREFIX = 'word-windows-edge-row-margins-'
MODES = (12, 14, 15)
BASIC = (
    ('left-disabled', 'left', None, 0, False),
    ('center-disabled', 'center', None, 0, False),
    ('right-disabled', 'right', None, 0, False),
    ('left', 'left', True, 0, False),
    ('center', 'center', True, 0, False),
    ('right', 'right', True, 0, False),
    ('left-indent', 'left', True, 400, False),
    ('center-indent', 'center', True, 400, False),
    ('rtl', 'right', True, 0, True),
)
FLAGS = (('absent', None), ('on', True), ('off', False))
MARGINS = ('explicit-0', 'explicit-10', 'explicit-108',
           'style-implicit', 'style-explicit', 'no-table-style')


def variants():
    for mode in MODES:
        for case, align, flag, indent, rtl in BASIC:
            yield f'{ROW_PREFIX}{case}-compat{mode}', mode, align, flag, indent, rtl, None
        for case in MARGINS:
            yield f'{MARGIN_PREFIX}{case}-compat{mode}', mode, 'center', None, 0, False, case
    for mode in (11, *MODES):
        for case, flag in FLAGS:
            yield f'{FLAG_PREFIX}{case}-compat{mode}', mode, 'left', flag, 0, False, None
    yield f'{MARGIN_PREFIX}mode-absent', None, 'center', None, 0, False, None


def table(align, indent, rtl, margins):
    props = '<w:bidiVisual/>' if rtl else ''
    props += f'<w:tblW w:w="2880" w:type="dxa"/><w:jc w:val="{align}"/>'
    if indent:
        props += f'<w:tblInd w:w="{indent}" w:type="dxa"/>'
    rules = ''.join(f'<w:{edge} w:val="single" w:sz="4" w:color="000000"/>'
                    for edge in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'))
    props += f'<w:tblBorders>{rules}</w:tblBorders><w:tblLayout w:type="fixed"/>'
    if margins == 'style-explicit':
        props = '<w:tblStyle w:val="Table Normal"/>' + props
    elif margins and margins.startswith('explicit-'):
        width = margins.rsplit('-', 1)[1]
        left_right = ''.join(f'<w:{side} w:w="{width}" w:type="dxa"/>' for side in ('left', 'right'))
        props += f'<w:tblCellMar>{left_right}</w:tblCellMar>'
    grid = '<w:tblGrid>' + '<w:gridCol w:w="1440"/>' * 2 + '</w:tblGrid>'
    rows = []
    for index, alignment in enumerate((None, 'left', 'center', 'right', None)):
        jc = f'<w:jc w:val="{alignment}"/>' if alignment else ''
        row = f'<w:tr><w:trPr><w:trHeight w:val="440" w:hRule="exact"/>{jc}</w:trPr>'
        for col in ('A', 'B'):
            row += (f'<w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr>'
                    f'<w:p>{run(f"R{index}{col}")}</w:p></w:tc>')
        rows.append(row + '</w:tr>')
    return f'<w:tbl><w:tblPr>{props}</w:tblPr>{grid}{"".join(rows)}</w:tbl>'


def generate(fixtures, seed=ROOT / 'public/fixtures/blank.docx'):
    with ZipFile(seed) as archive:
        original = {name: archive.read(name) for name in archive.namelist() if not name.endswith('/')}
    source_settings = original['word/settings.xml'].decode()
    source_doc = original['word/document.xml'].decode()
    mode_tag = r'(<w:compatSetting[^>]*w:name="compatibilityMode"[^>]*w:val=")\d+("[^>]*/>)'
    if source_doc.count('<w:body><w:p></w:p>') != 1:
        raise ValueError('Expected an empty body in blank.docx')
    if source_settings.count('<w:compat>') != 1 or 'alignTablesRowByRow' in source_settings:
        raise ValueError('Unexpected compatibility settings in blank.docx')
    for case, mode, align, flag, indent, rtl, margins in variants():
        parts = dict(original)
        settings, count = re.subn(mode_tag, lambda m: f'{m[1]}{mode}{m[2]}' if mode else '', source_settings)
        if count != 1:
            raise ValueError('Expected the mode in blank.docx')
        if flag is not None:
            row_setting = '<w:alignTablesRowByRow/>' if flag else '<w:alignTablesRowByRow w:val="0"/>'
            settings = settings.replace('<w:compat>', '<w:compat>' + row_setting, 1)
        body = f'<w:p>{run("Table starts")}</w:p>{table(align, indent, rtl, margins)}<w:p>{run("Table ends")}</w:p>'
        parts['word/document.xml'] = source_doc.replace('<w:body><w:p></w:p>', '<w:body>' + body, 1).encode()
        parts['word/settings.xml'] = settings.encode()
        if margins == 'no-table-style':
            styles, count = re.subn(r'<w:style [^>]*w:type="table"[^>]*>.*?</w:style>',
                                    '', parts['word/styles.xml'].decode(), flags=re.S)
            if count != 1:
                raise ValueError('Expected one table style in blank.docx')
            parts['word/styles.xml'] = styles.encode()
        name = case + '.docx'
        write(fixtures / name, parts)
        yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
