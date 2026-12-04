"""Generate padded nil and none horizontal paragraph borders."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def invisible_paragraph_edge_variants():
    for kind, spaces, spacings in (
        ('edge', (0, 4, 9), (0, 200)),
        ('only', (4, 9), (200,)),
        ('dash', (0, 4), (200,)),
    ):
        for value, edge, space, after in product(('none', 'nil'), ('top', 'bottom'), spaces, spacings):
            name = f'{PREFIX}invisible-{kind}-padding-{edge}-{value}-space{space}-after{after}'
            if kind == 'only':
                name = f'{PREFIX}invisible-padding-only-{edge}-{value}-space{space}-after{after}'
            yield name, kind, value, edge, space, after


def generate_invisible_paragraph_edges(output, fixtures=FIXTURES):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    for name, kind, value, edge, space, after in invisible_paragraph_edge_variants():
        upper = f'<w:{edge} w:val="{value}" w:sz="8" w:space="{space}" w:color="2233AA"/>'
        left_style = 'dashed' if kind == 'dash' else 'single'
        right_style = 'dashed' if kind == 'dash' else 'double'
        left = f'<w:left w:val="{left_style}" w:sz="8" w:space="4" w:color="548235"/>'
        right = f'<w:right w:val="{right_style}" w:sz="8" w:space="7" w:color="7030A0"/>'
        if kind == 'only':
            edges = upper
        elif edge == 'top':
            edges = upper + left + right
        else:
            edges = left + upper + right
        body = []
        for i in range(1, 5):
            borders = f'<w:pBdr>{edges}</w:pBdr>' if i == 2 else ''
            spacing = f'<w:spacing w:after="{after if borders else 0}"/>'
            label = run.replace('Reference before', f'Facing page {i}')
            body.append(f'<w:p><w:pPr>{borders}{spacing}</w:pPr>{label}</w:p>')
        xml = source[:paragraphs[0].start()] + ''.join(body) + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        parts = original.copy()
        parts['word/document.xml'] = xml.replace('w:right="1152"', 'w:right="1320"').encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_invisible_paragraph_edges(FIXTURES):
        print(fixture)
