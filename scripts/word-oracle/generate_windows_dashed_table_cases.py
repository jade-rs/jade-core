"""Generate one-cell tables to measure plain Windows Word dash patterns."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_colour_joins import FIXTURES, PREFIX


def variants():
    for direction, edge, width in product(('ltr', 'rtl'), ('left', 'top'), (4, 12, 16, 20)):
        yield f'word-windows-edge-isolated-dashed-table-{direction}-{edge}-size{width}', direction, edge, width


def generate(output, fixtures=FIXTURES):
    for name, direction, edge, width in variants():
        seed = f'{PREFIX}{direction}-aligned'
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml']
        grid = b'<w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="1440"/></w:tblGrid>'
        if xml.count(grid) != 1:
            raise ValueError(f'Expected two 1440-twip grid columns in {seed}')
        xml = xml.replace(grid, b'<w:tblGrid><w:gridCol w:w="2880"/></w:tblGrid>', 1)
        rows = re.findall(rb'<w:tr>.*?</w:tr>', xml)
        if len(rows) != 5:
            raise ValueError(f'Expected five rows in {seed}')
        cells = re.findall(rb'<w:tc>.*?</w:tc>', rows[0])
        if len(cells) != 2:
            raise ValueError(f'Expected two cells in {seed}')
        cell = cells[0].replace(b'<w:tcW w:w="1440"', b'<w:tcW w:w="2880"', 1)
        row = rows[0].replace(cells[0] + cells[1], cell, 1)
        xml = xml.replace(b''.join(rows), row, 1)
        borders = b''.join(
            f'<w:{side} w:val="dashed" w:sz="{width}" w:color="ED7D31"/>'.encode()
            if side == edge else f'<w:{side} w:val="nil"/>'.encode()
            for side in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV')
        )
        xml, count = re.subn(rb'<w:tblBorders>.*?</w:tblBorders>',
                             b'<w:tblBorders>' + borders + b'</w:tblBorders>', xml, count=1)
        if count != 1:
            raise ValueError(f'Expected table rules in {seed}')
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate(FIXTURES):
        print(fixture)
