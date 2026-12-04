"""Generate floating pictures aligned inside table cells on facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def facing_cell_picture_variants():
    for start, mirror, side in product((0, 1, 2), (0, 1), ('inside', 'outside')):
        picture = f'word-windows-edge-facing-picture-align-{side}-start{start}-mirror{mirror}'
        yield picture.replace('facing-picture-align-', 'facing-cell-picture-'), picture


def generate_facing_cell_pictures(output, pictures=FIXTURES):
    for name, picture in facing_cell_picture_variants():
        with ZipFile(pictures / f'{picture}.docx') as source:
            parts = {name: source.read(name) for name in source.namelist()}
        document = parts['word/document.xml'].decode()
        document = document.replace(
            '<wp:positionV relativeFrom="page"><wp:posOffset>1143000</wp:posOffset>',
            '<wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset>',
        )
        table = ('<w:tbl><w:tblPr><w:tblW w:w="4320" w:type="dxa"/>'
                 '<w:tblLayout w:type="fixed"/><w:tblCellMar>'
                 '<w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/>'
                 '</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4320"/></w:tblGrid>'
                 '<w:tr><w:trPr><w:trHeight w:val="960" w:hRule="exact"/></w:trPr>'
                 '<w:tc><w:tcPr><w:tcW w:w="4320" w:type="dxa"/></w:tcPr>')
        document = re.sub(
            r'<w:p><w:r><w:drawing>.*?</w:drawing></w:r></w:p>',
            lambda match: table + match[0] + '</w:tc></w:tr></w:tbl>', document, flags=re.S,
        )
        parts['word/document.xml'] = document.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_facing_cell_pictures(FIXTURES):
        print(fixture)
