"""Generate Windows Word border boxes with paragraph keep options."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_flow_boundary_cases import generate_hairline_flow
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge
from generate_windows_script_cases import write


def unmarked_dotted_keep_variants():
    for width, flow in product((8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-dotted-full-size{width}-automatic-{flow}-keep-next'
        yield seed, f'{PREFIX}dotted-size{width}-keep-next-unmarked-{flow}', None


def generate_unmarked_dotted_keeps(output, fixtures=FIXTURES):
    def change(box, index, _):
        return update_edge(box, 'between', lambda edge: '')

    yield from generate_variants(output, fixtures, unmarked_dotted_keep_variants, change)


def explicit_keep_hairline_variants():
    for style, width, flow in product(('single', 'double'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}hairline-divider-{style}-size{width}-explicit-{flow}'
        yield seed, f'{PREFIX}hairline-{style}-size{width}-keep-explicit-{flow}', None


def generate_explicit_keep_hairlines(output, fixtures=FIXTURES):
    for seed, name, _ in explicit_keep_hairline_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'<w:p><w:pPr>(?=<w:pBdr>(?:(?!</w:p>).)*<w:t>Second paragraph</w:t>)',
            '<w:p><w:pPr><w:keepNext/>', xml,
        )
        if count != 1:
            raise ValueError(f'Expected the second paragraph in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def keep_hairline_variants(kind):
    for style, width, flow in product(('single', 'double'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-dashed-full-size{width}-automatic-{flow}-keep-{kind}'
        yield seed, f'{PREFIX}hairline-{style}-size{width}-keep-{kind}-{flow}', style


def keep_next_hairline_variants():
    yield from keep_hairline_variants('next')


def keep_lines_hairline_variants():
    yield from keep_hairline_variants('lines')


def generate_keep_next_hairlines(output, fixtures=FIXTURES):
    yield from generate_hairline_flow(output, fixtures, variants=keep_next_hairline_variants)


def generate_keep_lines_hairlines(output, fixtures=FIXTURES):
    yield from generate_hairline_flow(output, fixtures, variants=keep_lines_hairline_variants)


def wrapping_hairline_variants():
    for width, flow in product((8, 16), ('page', 'column')):
        seed = f'{PREFIX}hairline-double-size{width}-keep-lines-{flow}'
        yield seed, f'{PREFIX}hairline-double-size{width}-wrap-{flow}', None


def generate_wrapping_hairlines(output, fixtures=FIXTURES):
    for seed, name, _ in wrapping_hairline_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'<w:keepLines/>', '', xml)
        if count != 1:
            raise ValueError(f'Expected one keep-lines setting in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def same_flow_keep_variants():
    for width, kind in product((8, 16), ('next', 'lines')):
        seed = f'{PREFIX}hairline-double-size{width}-keep-{kind}-page'
        yield seed, f'{PREFIX}hairline-double-size{width}-same-flow-keep-{kind}', None


def generate_same_flow_keeps(output, fixtures=FIXTURES):
    for seed, name, _ in same_flow_keep_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgSz\b[^>]* w:h=)"3900"', r'\g<1>"15840"', xml)
        if count != 1:
            raise ValueError(f'Expected the short page in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def hairline_dot_grid_variants():
    for kind, offset in product(('next', 'lines'), range(-6, 7)):
        if offset:
            seed = f'{PREFIX}hairline-double-size16-same-flow-keep-{kind}'
            shift = f'{"p" if offset > 0 else "m"}{abs(offset)}'
            yield seed, f'{seed}-shift-{shift}', offset


def generate_hairline_dot_grid(output, fixtures=FIXTURES):
    for seed, name, offset in hairline_dot_grid_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgMar\b[^>]* w:top=)"(\d+)"',
                             lambda match: f'{match[1]}"{int(match[2]) + offset}"', xml)
        if count != 1:
            raise ValueError(f'Expected one top margin in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_unmarked_dotted_keeps(FIXTURES):
        print(fixture)

    for fixture in generate_explicit_keep_hairlines(FIXTURES):
        print(fixture)
    for fixture in generate_keep_next_hairlines(FIXTURES):
        print(fixture)
    for fixture in generate_keep_lines_hairlines(FIXTURES):
        print(fixture)
    for fixture in generate_wrapping_hairlines(FIXTURES):
        print(fixture)
    for fixture in generate_same_flow_keeps(FIXTURES):
        print(fixture)
    for fixture in generate_hairline_dot_grid(FIXTURES):
        print(fixture)
