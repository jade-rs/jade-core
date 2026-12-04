"""Generate Word controls for logical RTL cell margins."""

from dataclasses import dataclass
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import FIXTURES
from generate_windows_rtl_spaced_table_cases import PREFIX as RTL_PREFIX

PREFIX = 'word-windows-edge-rtl-logical-margin-'


@dataclass(frozen=True)
class Case:
    scope: str
    mode: int
    align: str
    gap: int
    side: str = 'both'
    right_text: bool = False

    @property
    def name(self):
        spacing = 'collapsed' if self.gap < 0 else f'gap{self.gap}'
        text = '-right-text' if self.right_text else ''
        return f'{PREFIX}{self.scope}-{self.align}-{spacing}-{self.side}-compat{self.mode}{text}'


def table_cases():
    for mode, align, gap in product((12, 14, 15), ('left', 'center', 'right'), (-1, 0, 80)):
        yield Case('table', mode, align, gap)


def override_cases():
    for mode, align, gap, side, text in product(
            (12, 15), ('center', 'right'), (0, 80), ('start', 'end'), (False, True)):
        yield Case('cell', mode, align, gap, side, text)
    for mode, align, gap in product((12, 14, 15), ('center', 'right'), (0, 80)):
        yield Case('row', mode, align, gap)


def generate(output, cases, fixtures=FIXTURES):
    for case in cases:
        seed = fixtures / f'{RTL_PREFIX}{case.align}-gap{max(case.gap,0)}-left20-compat{case.mode}.docx'
        with ZipFile(seed) as document:
            parts = {entry: document.read(entry) for entry in document.namelist()}
        xml = parts['word/document.xml']
        left = b'<w:start w:w="120" w:type="dxa"/>'
        right = b'<w:end w:w="20" w:type="dxa"/>'
        if case.scope == 'table':
            xml, tables = re.subn(rb'<w:tblCellMar>.*?</w:tblCellMar>',
                                  b'<w:tblCellMar>' + left + right + b'</w:tblCellMar>', xml)
            if tables != 1:
                raise ValueError(f'Expected one table margin in {seed}')
            if case.gap < 0:
                spacing = b'<w:tblCellSpacing w:w="0" w:type="dxa"/>'
                if xml.count(spacing) != 1:
                    raise ValueError(f'Expected explicit zero gaps in {seed}')
                xml = xml.replace(spacing,b'',1)
        elif case.scope == 'row':
            row_props = b'<w:tblPrEx><w:tblCellMar>' + left + right + b'</w:tblCellMar></w:tblPrEx>'
            xml, rows = re.subn(rb'<w:tr>(?=<w:trPr>)', b'<w:tr>' + row_props, xml)
            if rows != 5:
                raise ValueError(f'Expected five original rows in {seed}')
        else:
            margin = left if case.side == 'start' else b'<w:end w:w="120" w:type="dxa"/>'

            def set_first_cell(row):
                return row[0].replace(b'</w:tcPr>', b'<w:tcMar>' + margin + b'</w:tcMar></w:tcPr>', 1)

            xml, rows = re.subn(rb'<w:tr>.*?</w:tr>', set_first_cell, xml)
            if rows != 5:
                raise ValueError(f'Expected five original rows in {seed}')
            if case.right_text:
                if xml.count(b'<w:p><w:r') != 12:
                    raise ValueError(f'Expected ten cell paragraphs and body controls in {seed}')
                start,_,table = xml.partition(b'<w:tbl>')
                table,close,end = table.partition(b'</w:tbl>')
                table = table.replace(b'<w:p><w:r', b'<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r')
                xml = start + b'<w:tbl>' + table + close + end
        parts['word/document.xml'] = xml
        write(output / f'{case.name}.docx', parts)
        yield case.name


if __name__ == '__main__':
    for name in generate(FIXTURES, (*table_cases(), *override_cases())):
        print(name)
