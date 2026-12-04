"""Generate Windows Word table cases with one populated grid column."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_rtl_spaced_table_cases import PREFIX as RTL_PREFIX
from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import FIXTURES, PREFIX as LTR_PREFIX


def variants():
    for direction, gap, mode, side in product(('ltr', 'rtl'), (0, 80), (12, 15), ('before', 'after')):
        name = f'word-windows-edge-omitted-grid-{direction}-gap{gap}-{side}-compat{mode}'
        yield name, direction, gap, mode, side
    for direction in ('ltr', 'rtl'):
        yield f'word-windows-edge-canonical-single-grid-{direction}-gap80-compat12', direction, 80, 12, None


def generate(output, fixtures=FIXTURES):
    for name, direction, gap, mode, side in variants():
        seed = (f'{LTR_PREFIX}right-spacing{gap}-leading20-compat{mode}' if direction == 'ltr'
                else f'{RTL_PREFIX}right-gap{gap}-left20-compat{mode}')
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        omitted_cell = 1 if side == 'after' else 0

        def omit(match):
            row = match[0]
            cells = re.findall(rb'<w:tc>.*?</w:tc>', row)
            if len(cells) != 2:
                raise ValueError(f'Expected two cells in {seed}')
            row = row.replace(cells[omitted_cell], b'', 1)
            if side is None:
                return row
            edge = side.title()
            gap_xml = f'<w:grid{edge} w:val="1"/><w:w{edge} w:w="1440" w:type="dxa"/>'.encode()
            return row.replace(b'<w:trPr>', b'<w:trPr>' + gap_xml, 1)

        xml, rows = re.subn(rb'<w:tr>.*?</w:tr>', omit, parts['word/document.xml'])
        if rows != 5:
            raise ValueError(f'Expected five rows in {seed}')
        if side is None:
            grid = b'<w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="1440"/></w:tblGrid>'
            if xml.count(grid) != 1:
                raise ValueError(f'Expected two 1440-twip grid columns in {seed}')
            xml = xml.replace(grid, b'<w:tblGrid><w:gridCol w:w="2880"/></w:tblGrid>', 1)
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate(FIXTURES):
        print(fixture)
