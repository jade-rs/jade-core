"""Generate Windows Word controls for right-to-left table placement and rules."""

from dataclasses import dataclass, replace
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import FIXTURES, PREFIX as TABLE_PREFIX

PREFIX = 'word-windows-edge-spaced-direction-rtl-'


@dataclass(frozen=True)
class Case:
    mode: int
    alignment: str
    spacing: int
    left: int
    suffix: str = ''
    right: int = 0
    cell_side: str | None = None
    right_text: bool = False
    table_style: bool = True
    row_alignment: bool = True
    indent: int | None = None
    frame: tuple[int, int] = (12, 12)
    logical: bool = False
    collapsed: bool = False

def fixture_name(case):
    base = f'{PREFIX}{case.alignment}-gap{case.spacing}-left{case.left}'
    if case.right:
        base += f'-right{case.right}'
    return f'{base}-compat{case.mode}{case.suffix}'


def placement_cases():
    for mode, align, spacing, left in product((12, 14, 15), ('left', 'center', 'right'),
                                              (0, 80), (0, 20, 100)):
        yield Case(mode, align, spacing, left)
    for mode, align, spacing, left in product((12, 15), ('left', 'center', 'right'),
                                              (0, 80), (0, 20)):
        yield Case(mode, align, spacing, left, right=100)
    for mode, align, spacing in product((12, 15), ('center', 'right'), (0, 80)):
        yield Case(mode, align, spacing, 0, '-right-text', right=100, right_text=True)
    for mode, align, spacing, side in product((12, 15), ('left', 'right'), (0, 80), ('left', 'right')):
        yield Case(mode, align, spacing, 20, f'-first-cell-{side}100', cell_side=side)
    for mode, align, spacing in product((12, 14), ('left', 'right'), (0, 80)):
        base = Case(mode, align, spacing, 20)
        yield replace(base, suffix='-no-style', table_style=False)
        yield replace(base, suffix='-no-row-flag', row_alignment=False)
        yield replace(base, suffix='-no-style-or-flag', table_style=False, row_alignment=False)
        yield replace(base, suffix='-direct-zero-style', indent=0)
        yield replace(base, suffix='-direct-zero-no-style', table_style=False, indent=0)
        yield replace(base, suffix='-direct-nonzero-no-style', table_style=False, indent=120)
    for mode, spacing in product((12, 14), (0, 80)):
        yield Case(mode, 'center', spacing, 20, '-no-style', table_style=False)


def border_cases():
    for mode, alignment, left in product((12, 15), ('left', 'center', 'right'), (0, 20)):
        yield Case(mode, alignment, 0, left, '-collapsed-uniform', collapsed=True)
    for mode, align, spacing, frame in product((12, 15), ('left', 'center', 'right'), (0, 80),
                                               ((4, 12), (12, 4), (24, 12), (12, 24))):
        suffix = f'-frame{frame[0]}-{frame[1]}'
        base = Case(mode, align, spacing, 20, suffix, frame=frame)
        yield base
        if align == 'left' or 4 not in frame:
            continue
        yield replace(base, suffix=suffix + '-logical', logical=True)
        if spacing == 0:
            yield replace(base, suffix=suffix + '-collapsed-legacy', collapsed=True)
            yield replace(base, suffix=suffix + '-collapsed-logical', collapsed=True, logical=True)
    for mode, align, spacing, side in product((12, 15), ('center', 'right'), (0, 80),
                                              ('left', 'right')):
        widths = (0, 12) if side == 'left' else (12, 0)
        yield Case(mode, align, spacing, 0, f'-no-{side}-rule', frame=widths)


def table_xml(table, case):
    table = table.replace(b'<w:tblPr>', b'<w:tblPr><w:bidiVisual/>', 1)
    if case.alignment == 'left':
        table = table.replace(b'<w:jc w:val="center"/>', b'<w:jc w:val="left"/>', 1)
    if case.right:
        table = table.replace(b'<w:right w:w="0" w:type="dxa"/>',
                              f'<w:right w:w="{case.right}" w:type="dxa"/>'.encode(), 1)
    if case.collapsed or case.indent is not None:
        spacing = f'<w:tblCellSpacing w:w="{case.spacing}" w:type="dxa"/>'.encode()
        value = (b'' if case.collapsed else
                 spacing + f'<w:tblInd w:w="{case.indent}" w:type="dxa"/>'.encode())
        table = table.replace(spacing, value, 1)
    for legacy, logical, width in zip(('left', 'right'), ('start', 'end'), case.frame):
        if width == 12 and not case.logical:
            continue
        old = f'<w:{legacy} w:val="single" w:sz="12" w:color="000000"/>'.encode()
        side = logical if case.logical else legacy
        value = (f'w:val="single" w:sz="{width}" w:color="000000"' if width else 'w:val="nil"')
        if table.count(old) != 1:
            raise ValueError(f'Missing {legacy} frame in {fixture_name(case)}')
        table = table.replace(old, f'<w:{side} {value}/>'.encode(), 1)
    if case.cell_side:
        margin = f'<w:tcMar><w:{case.cell_side} w:w="100" w:type="dxa"/></w:tcMar>'.encode()
        table, rows = re.subn(rb'<w:tr>.*?</w:tr>',
                              lambda row: row[0].replace(b'</w:tcPr>', margin + b'</w:tcPr>', 1),
                              table)
        if rows != 5:
            raise ValueError(f'Expected five rows in {fixture_name(case)}')
    if case.right_text:
        if table.count(b'<w:p><w:r') != 10:
            raise ValueError(f'Expected ten cell paragraphs in {fixture_name(case)}')
        table = table.replace(b'<w:p><w:r', b'<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r')
    return table


def generate(output, cases, fixtures=FIXTURES):
    for case in cases:
        seed_align = 'center' if case.alignment == 'left' else case.alignment
        seed = fixtures / f'{TABLE_PREFIX}{seed_align}-spacing{case.spacing}-leading{case.left}-compat{case.mode}.docx'
        with ZipFile(seed) as archive:
            parts = {entry: archive.read(entry) for entry in archive.namelist()}
        start, _, table = parts['word/document.xml'].partition(b'<w:tbl>')
        table, close, end = table.partition(b'</w:tbl>')
        if not close:
            raise ValueError(f'Missing table in {seed}')
        parts['word/document.xml'] = start + b'<w:tbl>' + table_xml(table, case) + close + end
        if not case.table_style:
            parts['word/styles.xml'], count = re.subn(
                rb'<w:style [^>]*w:type="table"[^>]*>.*?</w:style>', b'',
                parts['word/styles.xml'], flags=re.S)
            if count != 1:
                raise ValueError(f'Expected one table style in {seed}')
        if not case.row_alignment:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(b'<w:alignTablesRowByRow/>', b'')
        write(output / f'{fixture_name(case)}.docx', parts)
        yield fixture_name(case)


if __name__ == '__main__':
    for fixture in generate(FIXTURES, (*placement_cases(), *border_cases())):
        print(fixture)
