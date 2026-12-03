"""Generate Word paragraph borders that continue across flow boundaries."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_script_cases import write


EXPLICIT_FLOWS = ('explicit-page', 'explicit-column')
AUTOMATIC_FLOWS = ('automatic-page', 'automatic-column')


def flow_variants(flows=EXPLICIT_FLOWS):
    for pattern, width, flow in product(PATTERNS, (8, 16), flows):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}'
        yield seed, f'{seed}-{flow}', flow


def generate_flow(output, fixtures=FIXTURES, *, flows=EXPLICIT_FLOWS):
    for seed, name, flow in flow_variants(flows):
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


if __name__ == '__main__':
    for name in generate_flow(FIXTURES, flows=EXPLICIT_FLOWS + AUTOMATIC_FLOWS):
        print(name)
