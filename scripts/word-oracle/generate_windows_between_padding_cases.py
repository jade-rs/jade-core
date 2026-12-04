"""Generate paragraph boxes with padded visible and invisible dividers."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def between_padding_variants():
    for style, space, shape in product(('nil', 'none', 'single'), (0, 4, 9), ('open-sides', 'box')):
        yield f'{PREFIX}between-spacing-{style}-space{space}-{shape}', style, space, shape, 8500


def between_page_padding_variants():
    for style, space, shape, height in product(
        ('nil', 'none'), (4, 9), ('open-sides', 'box'), (3900, 4400),
    ):
        name = f'{PREFIX}between-spacing-{style}-space{space}-{shape}-paper{height}'
        yield name, style, space, shape, height


def generate_between_padding(output, fixtures=FIXTURES, *, variants=between_padding_variants):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {name: archive.read(name) for name in archive.namelist()}
    source = original['word/document.xml'].decode()
    for name, style, space, shape, height in variants():
        divider = f'<w:between w:val="{style}" w:sz="8" w:space="{space}" w:color="BF9000"/>'

        def box(match):
            inner = re.sub(r'<w:between [^>]*/>', '', match[1])
            if shape == 'open-sides':
                inner = re.sub(r'<w:(?:top|bottom) [^>]*/>', '', inner)
            inner = inner.replace('w:val="dashSmallGap"', 'w:val="single"')
            return f'<w:pBdr>{inner}{divider}</w:pBdr>'

        xml, count = re.subn(r'<w:pBdr>(.*?)</w:pBdr>', box, source)
        if count != 3:
            raise ValueError(f'Expected three bordered paragraphs in {seed}')
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        parts = original.copy()
        parts['word/document.xml'] = xml.replace('w:h="3900"', f'w:h="{height}"').encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_between_padding(FIXTURES):
        print(fixture)
    for fixture in generate_between_padding(FIXTURES, variants=between_page_padding_variants):
        print(fixture)
