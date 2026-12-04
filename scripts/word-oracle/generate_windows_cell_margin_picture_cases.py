"""Generate floating pictures positioned from facing cell margins."""
from itertools import product
from zipfile import ZipFile
import re

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def cell_margin_picture_variants():
    for start, mirror, side in product((0, 1, 2), (0, 1), ('inside', 'outside')):
        seed = f'word-windows-edge-facing-cell-picture-{side}-start{start}-mirror{mirror}'
        yield seed.replace('-cell-picture-', '-cell-margin-picture-'), seed, side


def generate_cell_margin_pictures(output, fixtures=FIXTURES):
    for name, seed, side in cell_margin_picture_variants():
        with ZipFile(fixtures / f'{seed}.docx') as source:
            parts = {name: source.read(name) for name in source.namelist()}
        xml = parts['word/document.xml'].decode()
        xml = xml.replace('<w:left w:w="0" w:type="dxa"/>', '<w:left w:w="300" w:type="dxa"/>')
        xml = xml.replace('<w:right w:w="0" w:type="dxa"/>', '<w:right w:w="600" w:type="dxa"/>')
        replacement = (f'<wp:positionH relativeFrom="{side}Margin">'
                       '<wp:posOffset>76200</wp:posOffset></wp:positionH>')
        xml = re.sub(r'<wp:positionH\b.*?</wp:positionH>', replacement, xml)
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name

