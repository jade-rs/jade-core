"""Generate Windows table placement controls at frame and margin boundaries."""

from pathlib import Path
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_row_cases import MODES, ROW_PREFIX

FIXTURES = Path(__file__).resolve().parents[2] / 'public/fixtures'
PREFIX = 'word-windows-edge-spaced-table-margin-'
MARGINS = (0, 10, 15, 20, 100)


def variants():
    for mode in MODES:
        for align in ('center', 'right'):
            for spacing in (0, 80):
                for leading in MARGINS:
                    name = f'{PREFIX}{align}-spacing{spacing}-leading{leading}-compat{mode}'
                    yield name, mode, align, spacing, leading, None
    for mode in (12, 15):
        for trailing in MARGINS:
            name = f'{PREFIX}center-spacing0-trailing{trailing}-compat{mode}'
            yield name, mode, 'center', 0, 0, trailing


def generate(output, fixtures=FIXTURES):
    for name, mode, align, spacing, leading, trailing in variants():
        with ZipFile(fixtures / f'{ROW_PREFIX}{align}-compat{mode}.docx') as source:
            parts = {member: source.read(member) for member in source.namelist()}
        xml = parts['word/document.xml']
        alignment = f'<w:jc w:val="{align}"/>'.encode()
        if xml.count(b'</w:tblPr>') != 1 or alignment not in xml:
            raise ValueError(f'Unexpected table properties in {name}')
        gap = f'<w:tblCellSpacing w:w="{spacing}" w:type="dxa"/>'.encode()
        xml = xml.replace(alignment, alignment + gap, 1)
        # A 1.5pt frame has a 15-twip half-width.
        xml = xml.replace(b'w:val="single" w:sz="4" w:color="000000"',
                          b'w:val="single" w:sz="12" w:color="000000"')
        margins = (f'<w:tblCellMar><w:left w:w="{leading}" w:type="dxa"/>'
                   f'<w:right w:w="{trailing or 0}" w:type="dxa"/></w:tblCellMar>').encode()
        xml = xml.replace(b'</w:tblPr>', margins + b'</w:tblPr>', 1)
        if trailing is not None:
            before, _, table = xml.partition(b'<w:tbl>')
            table, _, after = table.partition(b'</w:tbl>')
            if table.count(b'<w:p><w:r') != 10:
                raise ValueError(f'Unexpected cell paragraphs in {name}')
            table = table.replace(b'<w:p><w:r', b'<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r')
            xml = before + b'<w:tbl>' + table + b'</w:tbl>' + after
        parts['word/document.xml'] = xml
        target = f'{name}.docx'
        write(output / target, parts)
        yield target


if __name__ == '__main__':
    for case in generate(FIXTURES):
        print(case)
