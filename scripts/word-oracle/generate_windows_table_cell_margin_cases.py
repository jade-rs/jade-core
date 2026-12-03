"""Generate Windows Word controls for per-cell margins in separated tables."""

from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import FIXTURES, PREFIX as TABLE_PREFIX

PREFIX = 'word-windows-edge-spaced-direction-cell-'


def variants():
    for mode, alignment, spacing, width, side in product(
            (12, 15), ('center', 'right'), (0, 80), (0, 100), ('left', 'right')):
        name = f'{PREFIX}{alignment}-gap{spacing}-{side}{width}-compat{mode}'
        yield name, mode, alignment, spacing, side, width, False
        if alignment == 'center':
            yield name + '-right-text', mode, alignment, spacing, side, width, True


def generate(output, fixtures=FIXTURES):
    for name, mode, alignment, spacing, side, width, right_text in variants():
        seed = fixtures / f'{TABLE_PREFIX}{alignment}-spacing{spacing}-leading20-compat{mode}.docx'
        with ZipFile(seed) as archive:
            parts = {entry: archive.read(entry) for entry in archive.namelist()}
        start, _, table = parts['word/document.xml'].partition(b'<w:tbl>')
        table, close, end = table.partition(b'</w:tbl>')
        if not close:
            raise ValueError(f'Missing table in {seed}')
        margin = f'<w:tcMar><w:{side} w:w="{width}" w:type="dxa"/></w:tcMar>'.encode()

        def set_first_cell(row):
            return row[0].replace(b'</w:tcPr>', margin + b'</w:tcPr>', 1)

        table, rows = re.subn(rb'<w:tr>.*?</w:tr>', set_first_cell, table)
        if rows != 5:
            raise ValueError(f'Expected five rows in {seed}')
        if right_text:
            if table.count(b'<w:p><w:r') != 10:
                raise ValueError(f'Expected ten cell paragraphs in {seed}')
            table = table.replace(b'<w:p><w:r', b'<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r')
        parts['word/document.xml'] = start + b'<w:tbl>' + table + b'</w:tbl>' + end
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate(FIXTURES):
        print(fixture)
