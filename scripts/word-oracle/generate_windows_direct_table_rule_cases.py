"""Generate Windows Word controls for direct and double table rules."""

from dataclasses import dataclass
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_rtl_spaced_table_cases import FIXTURES, PREFIX as RTL_PREFIX
from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import PREFIX as TABLE_PREFIX


@dataclass(frozen=True)
class Case:
    direction: str
    mode: int
    spacing: int
    side: str
    width: int
    kind: str = 'single'
    scope: str = 'cell'

    @property
    def name(self):
        gap = 'collapsed' if self.spacing < 0 else f'gap{self.spacing}'
        if self.kind == 'double':
            return f'word-windows-edge-double-rule-{self.direction}-{self.scope}-{gap}-size{self.width}'
        return f'word-windows-edge-direct-cell-rule-{self.direction}-{gap}-{self.side}{self.width}-compat{self.mode}'


def direct_rule_cases():
    for direction, mode, spacing, side in product(('rtl', 'ltr'), (12, 15), (-1, 0, 80), ('left', 'right')):
        forms = (side, {'left': 'start', 'right': 'end'}[side]) if direction == 'rtl' else (side,)
        for form, width in product(forms, (4, 20)):
            yield Case(direction, mode, spacing, form, width)


def double_rule_cases():
    for direction, scope, spacing, width in product(('ltr', 'rtl'), ('cell', 'table'), (-1, 0, 80), (4, 8, 16)):
        yield Case(direction, 15, spacing, 'left', width, 'double', scope)


def generate(output, cases, fixtures=FIXTURES):
    for case in cases:
        spacing = max(case.spacing, 0)
        seed = (f'{TABLE_PREFIX}center-spacing{spacing}-leading20-compat{case.mode}'
                if case.direction == 'ltr' else f'{RTL_PREFIX}center-gap{spacing}-left20-compat{case.mode}')
        with ZipFile(fixtures / f'{seed}.docx') as package:
            parts = {name: package.read(name) for name in package.namelist()}
        xml = parts['word/document.xml']
        if case.spacing < 0:
            xml = xml.replace(b'<w:tblCellSpacing w:w="0" w:type="dxa"/>', b'', 1)
        attrs = f'w:val="{case.kind}" w:sz="{case.width}" w:color="000000"'
        if case.scope == 'table':
            for edge in ('left', 'right', 'insideV'):
                before = f'<w:{edge} w:val="single" w:sz="12" w:color="000000"/>'.encode()
                if xml.count(before) != 1:
                    raise ValueError(f'Expected one {edge} rule in {seed}')
                xml = xml.replace(before, f'<w:{edge} {attrs}/>'.encode(), 1)
        else:
            rule = f'<w:tcBorders><w:{case.side} {attrs}/></w:tcBorders>'.encode()

            def set_first_cell(row):
                return row[0].replace(b'</w:tcPr>', rule + b'</w:tcPr>', 1)

            xml, count = re.subn(rb'<w:tr>.*?</w:tr>', set_first_cell, xml)
            if count != 5:
                raise ValueError(f'Expected five table rows in {seed}')
        parts['word/document.xml'] = xml
        write(output / f'{case.name}.docx', parts)
        yield case.name


if __name__ == '__main__':
    for fixture in generate(FIXTURES, (*direct_rule_cases(), *double_rule_cases())):
        print(fixture)
