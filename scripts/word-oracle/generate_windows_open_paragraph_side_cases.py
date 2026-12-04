"""Generate Windows Word side borders with and without a bottom sentinel."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def open_paragraph_side_variants():
    for bottom, flow, after in product(('open', 'nil'), ('isolated', 'adjacent'), (0, 80, 200)):
        name = f'{PREFIX}side-open-bottom-{bottom}-{flow}-after{after}'
        yield name, bottom, flow, after, None


def open_side_footer_variants():
    for bottom, (family, spacings, heights) in product(('open', 'nil'), (
        ('foot-controls', (80, 200), (2640, 2690, 2780)),
        ('footer-clip', (720, 1600), (2640,)),
    )):
        for after, height in product(spacings, heights):
            name = f'{PREFIX}side-{family}-{bottom}-isolated-after{after}-h{height}'
            yield name, bottom, 'isolated', after, height


def generate_open_paragraph_sides(output, fixtures=FIXTURES, *, variants=open_paragraph_side_variants):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    left = '<w:left w:val="single" w:sz="8" w:space="4" w:color="548235"/>'
    right = '<w:right w:val="double" w:sz="8" w:space="7" w:color="7030A0"/>'
    for name, bottom, flow, after, height in variants():
        lower = '<w:bottom w:val="nil" w:sz="8" w:space="4" w:color="2233AA"/>' if bottom == 'nil' else ''
        box = f'<w:pBdr>{left}{lower}{right}</w:pBdr>'
        body = []
        for i in range(1, 5):
            borders = box if i == 2 or (flow == 'adjacent' and i == 3) else ''
            spacing = f'<w:spacing w:after="{after if borders else 0}"/>'
            label = run.replace('Reference before', f'Facing page {i}')
            body.append(f'<w:p><w:pPr>{borders}{spacing}</w:pPr>{label}</w:p>')
        xml = source[:paragraphs[0].start()] + ''.join(body) + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        if height is not None:
            xml = xml.replace('w:h="3900"', f'w:h="{height}"')
        parts = original.copy()
        parts['word/document.xml'] = xml.replace('w:right="1152"', 'w:right="1320"').encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_open_paragraph_sides(FIXTURES):
        print(fixture)
    for fixture in generate_open_paragraph_sides(FIXTURES, variants=open_side_footer_variants):
        print(fixture)
