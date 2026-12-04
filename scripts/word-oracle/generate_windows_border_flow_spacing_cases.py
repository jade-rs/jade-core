"""Generate Word paragraph groups at spacing and page-break boundaries."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_script_cases import write


def spacing_flow_variants(gaps=(0,)):
    for pattern, width, flow, gap in product(('dashed', 'dotted'), (8, 16), ('page', 'column'), gaps):
        seed = f'{PREFIX}pattern-group-{pattern}-full-size{width}'
        yield seed, f'{seed}-flow-{flow}-gap{gap}', flow, gap


def generate_spacing_flow(output, fixtures=FIXTURES, *, gaps=(0,)):
    for seed, name, flow, gap in spacing_flow_variants(gaps):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgSz\b[^>]* w:h=)"15840"', lambda m: m[1] + '"3900"', xml)
        if count != 1:
            raise ValueError(f'Expected one page size in {seed}')
        if flow == 'column':
            xml, count = re.subn(r'<w:cols w:space="720"/>', '<w:cols w:space="720" w:num="2"/>', xml)
            if count != 1:
                raise ValueError(f'Expected one column layout in {seed}')
        xml, count = re.subn(r'(<w:between [^>]*w:space=)"4"', lambda m: m[1] + f'"{gap}"', xml)
        if count != 3:
            raise ValueError(f'Expected three separators in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def break_before_variants():
    for pattern, width, divider in product(PATTERNS, (8, 16), ('divider', 'unmarked')):
        base = f'{PREFIX}pattern-group-{pattern.lower()}'
        seed = f'{base}-full-size{width}' if divider == 'divider' else f'{base}-size{width}-unmarked-groups'
        yield seed, f'{base}-size{width}-{divider}-page-break-before', divider


def break_before_value_variants():
    for pattern, width, enabled in product(PATTERNS, (8, 16), ('0', '1')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}-matching-divider'
        yield seed, f'{seed}-page-break-before-{enabled}', enabled


def generate_break_before(output, fixtures=FIXTURES, *, explicit_values=False):
    if explicit_values:
        variants = break_before_value_variants()
    else:
        variants = ((seed, name, None) for seed, name, _ in break_before_variants())
    for seed, name, enabled in variants:
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        tag = '<w:pageBreakBefore/>' if enabled is None else f'<w:pageBreakBefore w:val="{enabled}"/>'
        xml, count = re.subn(
            r'<w:p><w:pPr>(?=<w:pBdr>(?:(?!</w:p>).)*<w:t>Second paragraph</w:t>)',
            '<w:p><w:pPr>' + tag, xml,
        )
        if count != 1:
            raise ValueError(f'Expected the second grouped paragraph in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate_spacing_flow(FIXTURES, gaps=(0, 8)):
        print(name)
    for name in generate_break_before(FIXTURES):
        print(name)
    for name in generate_break_before(FIXTURES, explicit_values=True):
        print(name)
