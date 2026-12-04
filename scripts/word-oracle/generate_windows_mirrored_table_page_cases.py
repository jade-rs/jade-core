"""Generate multipage tables with asymmetric facing margins."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def mirrored_table_page_variants():
    for start, mirror, repeat in product((1, 2), (0, 1), (0, 1)):
        name = f'word-windows-edge-table-mirrored-page-flow-start{start}-mirror{mirror}-repeat{repeat}'
        yield name, start, mirror, repeat


def generate_mirrored_table_pages(output, fixtures=FIXTURES):
    for name, start, mirror, repeat in mirrored_table_page_variants():
        seed = f'{PREFIX}numbered-page-stories-start{start}-evenodd1-title0.docx'
        with ZipFile(fixtures / seed) as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', xml, re.S))
        run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
        rows = []
        for index in range(1, 15):
            header = '<w:tblHeader/>' if index == 1 and repeat else ''
            props = f'<w:trPr><w:cantSplit/><w:trHeight w:val="500" w:hRule="exact"/>{header}</w:trPr>'
            cells = []
            for side in ('A', 'B'):
                label = run.replace('Body page 1', f'Row{index:02d} {side}')
                cells.append(f'<w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr><w:p>{label}</w:p></w:tc>')
            rows.append(f'<w:tr>{props}{"".join(cells)}</w:tr>')
        borders = ''.join(f'<w:{edge} w:val="single" w:sz="4" w:color="000000"/>'
                          for edge in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'))
        table = ('<w:tbl><w:tblPr><w:tblW w:w="2880" w:type="dxa"/><w:jc w:val="left"/>'
                 f'<w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr>'
                 '<w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="1440"/></w:tblGrid>'
                 + ''.join(rows) + '</w:tbl>')
        after = run.replace('Body page 1', 'After table')
        xml = xml[:paragraphs[0].start()] + table + f'<w:p>{after}</w:p>' + xml[paragraphs[-1].end():]
        parts['word/document.xml'] = xml.replace('w:right="1152"', 'w:right="1320"').encode()
        if mirror:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(
                b'<w:proofState', b'<w:mirrorMargins/><w:proofState')
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_mirrored_table_pages(FIXTURES):
        print(fixture)
