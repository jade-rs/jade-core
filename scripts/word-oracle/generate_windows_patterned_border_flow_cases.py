"""Generate Word paragraph borders that continue across flow boundaries."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_script_cases import write


EXPLICIT_FLOWS = ('explicit-page', 'explicit-column')
AUTOMATIC_FLOWS = ('automatic-page', 'automatic-column')


def flow_variants(flows=EXPLICIT_FLOWS, *, matching_divider=False):
    for pattern, width, flow in product(PATTERNS, (8, 16), flows):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}'
        if matching_divider:
            seed += '-matching-divider'
        yield seed, f'{seed}-{flow}', flow


def generate_flow(output, fixtures=FIXTURES, *, flows=EXPLICIT_FLOWS, matching_divider=False):
    for seed, name, flow in flow_variants(flows, matching_divider=matching_divider):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if flow in AUTOMATIC_FLOWS:
            xml, count = re.subn(r'(<w:pgSz\b[^>]* w:h=)"15840"', lambda m: m[1] + '"3900"', xml)
        else:
            kind = flow.removeprefix('explicit-')
            text = '<w:t>Second paragraph</w:t>'
            xml, count = re.subn(text, f'{text}<w:br w:type="{kind}"/><w:t>Continued across {kind}</w:t>', xml)
        if count != 1:
            raise ValueError(f'Expected one flow boundary in {seed}')
        if flow.endswith('column'):
            xml, count = re.subn(r'<w:cols w:space="720"/>', '<w:cols w:space="720" w:num="2"/>', xml)
            if count != 1:
                raise ValueError(f'Expected one column layout in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def related_flow_variants():
    for style, width, flow in product(('single', 'double', 'unmarked'), (8, 16), ('page', 'column')):
        if style == 'unmarked':
            seed = f'{PREFIX}pattern-group-dashed-size{width}-unmarked-groups'
        else:
            seed = f'{PREFIX}colour-group-size{width}-space4'
        yield seed, f'{PREFIX}border-flow-{style}-size{width}-automatic-{flow}', style, flow


def generate_related_flow(output, fixtures=FIXTURES):
    for seed, name, style, flow in related_flow_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if style == 'single':
            xml, count = re.subn(
                r'(<w:(?:top|bottom|left|right|between) w:val=)"double"',
                lambda m: m[1] + '"single"', xml,
            )
            if count != 15:
                raise ValueError(f'Expected three double paragraph boxes in {seed}')
        xml, count = re.subn(r'(<w:pgSz\b[^>]* w:h=)"15840"', lambda m: m[1] + '"3900"', xml)
        if count != 1:
            raise ValueError(f'Expected one page size in {seed}')
        if flow == 'column':
            xml, count = re.subn(r'<w:cols w:space="720"/>', '<w:cols w:space="720" w:num="2"/>', xml)
            if count != 1:
                raise ValueError(f'Expected one column layout in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate_flow(FIXTURES, flows=EXPLICIT_FLOWS + AUTOMATIC_FLOWS):
        print(name)
    for name in generate_related_flow(FIXTURES):
        print(name)
    for name in generate_flow(FIXTURES, flows=AUTOMATIC_FLOWS, matching_divider=True):
        print(name)
