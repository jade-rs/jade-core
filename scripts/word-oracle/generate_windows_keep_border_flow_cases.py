"""Generate Windows Word paragraph-box cases with keeps across the flow boundary."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def keep_flow_variants(kind):
    if kind not in ('next', 'lines'):
        raise ValueError(f'Unhandled keep kind: {kind}')
    for pattern, width, flow in product(('dashed', 'dotted'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-{pattern}-full-size{width}-automatic-{flow}'
        yield seed, f'{seed}-keep-{kind}'


def generate_keep_flow(output, fixtures=FIXTURES, *, kind):
    for seed, name in keep_flow_variants(kind):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        tag = 'keepNext' if kind == 'next' else 'keepLines'
        xml, count = re.subn(
            r'<w:p><w:pPr>(?=<w:pBdr>(?:(?!</w:p>).)*<w:t>Second paragraph</w:t>)',
            f'<w:p><w:pPr><w:{tag}/>', xml,
        )
        if count != 1:
            raise ValueError(f'Expected the second boxed paragraph in {seed}')
        if kind == 'lines':
            text = '<w:t>Second paragraph</w:t>'
            xml = xml.replace(text, text + '<w:br/><w:t>Second line</w:t><w:br/><w:t>Third line</w:t>')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for kind in ('lines', 'next'):
        for name in generate_keep_flow(FIXTURES, kind=kind):
            print(name)
