"""Generate Windows Word floating-table probes for inside and outside anchors."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write

PREFIX = 'word-windows-edge-floating-facing-'


def floating_facing_variants():
    for start, mirror, anchor, alignment in product(
        (1, 2), (0, 1), ('page', 'margin'), ('inside', 'outside'),
    ):
        name = f'{PREFIX}{anchor}-{alignment}-start{start}-mirror{mirror}'
        yield name, start, mirror, anchor, alignment, False, 14, 120
    for alignment in ('inside', 'outside'):
        name = f'{PREFIX}margin-{alignment}-start2-mirror1-asymmetric'
        yield name, 2, 1, 'margin', alignment, True, 14, 120
    for start, alignment, mode in product((0, 2), ('inside', 'outside'), (12, 14, 15)):
        if (start, mode) != (2, 14):
            name = f'{PREFIX}margin-{alignment}-start{start}-mirror1-compat{mode}'
            yield name, start, 1, 'margin', alignment, False, mode, 120
    for anchor, gap in product(('margin', 'page'), (0, 40, 360)):
        name = f'{PREFIX}{anchor}-outside-start1-mirror0-gap{gap}'
        yield name, 1, 0, anchor, 'outside', False, 14, gap


def generate_floating_facing(output, fixtures=FIXTURES):
    for name, start, mirror, anchor, alignment, asymmetric, mode, gap in floating_facing_variants():
        seed_start = 2 if start == 0 else start
        seed = f'word-windows-edge-table-mirrored-page-flow-start{seed_start}-mirror{mirror}-repeat0'
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        table = re.search(r'<w:tbl>.*?</w:tblGrid>', xml, re.S)[0]
        row = re.search(r'<w:tr>.*?</w:tr>', xml, re.S)[0]
        paragraph = re.search(r'<w:p>.*?</w:p>', xml[xml.rindex('<w:p>'):], re.S)[0]
        frame = (
            f'<w:tblpPr w:leftFromText="120" w:rightFromText="{gap}" w:topFromText="0" '
            f'w:bottomFromText="0" w:vertAnchor="text" w:horzAnchor="{anchor}" '
            f'w:tblpXSpec="{alignment}" w:tblpY="0"/>'
        )
        table = table.replace('<w:tblPr>', '<w:tblPr>' + frame)
        if asymmetric:
            table = table.replace(
                '<w:tblLayout w:type="fixed"/>',
                '<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="48" w:type="dxa"/>'
                '<w:right w:w="240" w:type="dxa"/></w:tblCellMar>',
            )
        pages = []
        for index in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if index > 1 else ''
            body = paragraph.replace(
                '<w:p>', f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>', 1,
            ).replace('After table', f'Anchor page {index}')
            pages.append(body + table + row.replace('Row01', f'Table{index:02d}') + '</w:tbl>')
        start_body = xml.index('<w:body>') + len('<w:body>')
        end_body = xml.index('<w:sectPr', start_body)
        document = (
            xml[:start_body] + ''.join(pages) + paragraph + xml[end_body:]
        )
        if start == 0:
            document = document.replace('<w:pgNumType w:start="2"/>', '<w:pgNumType w:start="0"/>')
        parts['word/document.xml'] = document.encode()
        if mode != 14:
            parts['word/settings.xml'] = re.sub(
                rb'(w:name="compatibilityMode"[^>]*?w:val=")14(")',
                rb'\g<1>' + str(mode).encode() + rb'\2', parts['word/settings.xml'],
            )
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate_floating_facing(FIXTURES):
        print(name)
