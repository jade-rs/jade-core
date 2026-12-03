"""Generate Windows Word controls for asymmetric separated table borders."""

from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_spacing_margin_cases import FIXTURES, PREFIX

ASYMMETRIC_FRAMES = ((4, 12), (12, 4), (0, 12), (12, 0))
CELL_RULES = ((0, 12, 12), (4, 12, 12), (12, 4, 12), (12, 0, 12), (12, 12, 0),
              (0, 4, 12), (0, 12, 0), (4, 12, 0), (12, 0, 4), (0, 4, 0))
EDGE_RULES = ((0, 12, 12), (12, 0, 12), (12, 12, 0))


def name(mode, align, gap, margin):
    return f'{PREFIX}{align}-spacing{gap}-leading{margin}-compat{mode}'


def variants():
    for mode in (12, 15):
        for align in ('center', 'right'):
            for gap in (0, 80):
                source = name(mode, align, gap, 20)
                for left, right in ASYMMETRIC_FRAMES:
                    yield f'{source}-frame{left}-{right}', source, (left, 12, right), 2, False
    for margin in (0, 10, 20):
        source = name(15, 'center', 0, margin)
        for rules in CELL_RULES:
            left, inner, right = rules
            if margin == 20 and inner == 12 and (left, right) in ASYMMETRIC_FRAMES:
                continue
            yield f'{source}-cell-rules{left}-{inner}-{right}', source, rules, 2, False
        for left, inner, right in EDGE_RULES:
            case = f'{source}-cell-rules{left}-{inner}-{right}'
            yield case + '-right-text', source, (left, inner, right), 2, True
            if margin != 10:
                for count in (1, 3):
                    yield f'{case}-cols{count}', source, (left, inner, right), count, False
    for margin in (10, 15, 20, 100):
        source = name(15, 'center', 0, margin)
        yield source + '-right-text', source, (12, 12, 12), 2, True


def set_columns(table, count):
    table = table.replace(b'<w:tblW w:w="2880"', f'<w:tblW w:w="{1440 * count}"'.encode(), 1)
    column = b'<w:gridCol w:w="1440"/>'
    if table.count(column) != 2:
        raise ValueError('Expected two input columns')

    def resize_row(match):
        row = match[0]
        cells = re.findall(rb'<w:tc>.*?</w:tc>', row)
        if len(cells) != 2:
            raise ValueError('Expected two input cells')
        if count == 1:
            return row.replace(cells[1], b'')
        third, found = re.subn(rb'(>R[0-4])B(<)', rb'\1C\2', cells[1])
        if found != 1:
            raise ValueError('Expected the second cell label')
        return row.replace(cells[1], cells[1] + third)

    table, rows = re.subn(rb'<w:tr>.*?</w:tr>', resize_row, table.replace(column * 2, column * count, 1))
    if rows != 5:
        raise ValueError('Expected five input rows')
    return table


def generate(output, fixtures=FIXTURES):
    for case, source, rules, columns, right_text in variants():
        with ZipFile(fixtures / f'{source}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        prefix, _, table = parts['word/document.xml'].partition(b'<w:tbl>')
        table, _, suffix = table.partition(b'</w:tbl>')
        for side, width in zip(('left', 'insideV', 'right'), rules):
            value = (f'w:val="single" w:sz="{width}" w:color="000000"'
                     if width else 'w:val="nil"')
            old = f'<w:{side} w:val="single" w:sz="12" w:color="000000"/>'.encode()
            if old not in table:
                raise ValueError(f'Missing {side} rule in {source}')
            table = table.replace(old, f'<w:{side} {value}/>'.encode(), 1)
        if columns != 2:
            table = set_columns(table, columns)
        if right_text:
            if table.count(b'<w:p><w:r') != 10:
                raise ValueError(f'Unexpected cell paragraphs in {source}')
            table = table.replace(b'<w:p><w:r', b'<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r')
        parts['word/document.xml'] = prefix + b'<w:tbl>' + table + b'</w:tbl>' + suffix
        target = f'{case}.docx'
        write(output / target, parts)
        yield target


if __name__ == '__main__':
    for case in generate(FIXTURES):
        print(case)
