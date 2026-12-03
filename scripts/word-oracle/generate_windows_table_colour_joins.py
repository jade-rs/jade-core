"""Generate Windows Word controls for coloured table rule junctions."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_rtl_spaced_table_cases import FIXTURES, PREFIX as RTL_PREFIX
from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import PREFIX as TABLE_PREFIX

PREFIX = 'word-windows-edge-table-coloured-joins-'
HORIZONTAL_RULES = {
    'thin-horizontal': (4, '000000'),
    'wide-horizontal': (20, '000000'),
    'colour-horizontal': (4, 'C65911'),
}


def rule_variants(styles):
    for direction, merged, style in product(('ltr', 'rtl'), (False, True), styles):
        kind = 'merged' if merged else 'aligned'
        suffix = f'-{style}' if style else ''
        yield f'{PREFIX}{direction}-{kind}{suffix}', direction, merged, style


def variants():
    return rule_variants(('', 'thin-horizontal'))


def priority_variants():
    return rule_variants(('wide-horizontal', 'colour-horizontal'))


def generate(output, fixtures=FIXTURES):
    for name, direction, merged, style in (*variants(), *priority_variants()):
        seed = (f'{RTL_PREFIX}center-gap0-left20-compat15' if direction == 'rtl'
                else f'{TABLE_PREFIX}center-spacing0-leading20-compat15')
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].replace(b'<w:tblCellSpacing w:w="0" w:type="dxa"/>', b'', 1)
        for side, colour in (('left', '7030A0'), ('right', '00B050'), ('insideV', '4472C4')):
            old = f'<w:{side} w:val="single" w:sz="12" w:color="000000"/>'.encode()
            if xml.count(old) != 1:
                raise ValueError(f'Expected one vertical {side} rule in {seed}')
            xml = xml.replace(old, old.replace(b'000000', colour.encode()), 1)
        if merged:
            rows = re.findall(rb'<w:tr>.*?</w:tr>', xml)
            if len(rows) != 5:
                raise ValueError(f'Expected five rows in {seed}')
            middle = rows[2]
            cells = re.findall(rb'<w:tc>.*?</w:tc>', middle)
            if len(cells) != 2:
                raise ValueError(f'Expected two centre row cells in {seed}')
            wide = cells[0].replace(b'<w:tcW w:w="1440" w:type="dxa"/>',
                                    b'<w:tcW w:w="2880" w:type="dxa"/><w:gridSpan w:val="2"/>')
            xml = xml.replace(middle, middle.replace(cells[0] + cells[1], wide), 1)
        if style:
            old = b'<w:insideH w:val="single" w:sz="12" w:color="000000"/>'
            if xml.count(old) != 1:
                raise ValueError(f'Expected an inside horizontal rule in {seed}')
            width, colour = HORIZONTAL_RULES[style]
            new = f'<w:insideH w:val="single" w:sz="{width}" w:color="{colour}"/>'.encode()
            xml = xml.replace(old, new, 1)
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate(FIXTURES):
        print(fixture)
