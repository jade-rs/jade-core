"""Generate fixed horizontal margin and vertical alignment cases in cells."""
from itertools import product
from zipfile import ZipFile
import re

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def cell_fixed_margin_variants():
    for start, mirror, side in product((0, 1), (0, 1), ('left', 'right')):
        seed = f'word-windows-edge-facing-cell-margin-picture-inside-start{start}-mirror{mirror}'
        yield f'word-windows-edge-cell-fixed-picture-{side}-start{start}-mirror{mirror}', seed, side


def cell_vertical_picture_variants():
    for start, mirror, side in product((0, 1), (0, 1), ('inside', 'outside')):
        seed = f'word-windows-edge-facing-cell-margin-picture-inside-start{start}-mirror{mirror}'
        yield f'word-windows-edge-cell-vertical-picture-{side}-start{start}-mirror{mirror}', seed, side


def generate_cell_fixed_margin_pictures(output, fixtures=FIXTURES):
    for name, seed, side in cell_fixed_margin_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode().replace(
            '<wp:positionH relativeFrom="insideMargin">', f'<wp:positionH relativeFrom="{side}Margin">',
        )
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_cell_vertical_pictures(output, fixtures=FIXTURES):
    for name, seed, side in cell_vertical_picture_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode().replace(
            '<wp:positionH relativeFrom="insideMargin">', '<wp:positionH relativeFrom="margin">',
        )
        xml = re.sub(r'<wp:positionV\b.*?</wp:positionV>',
                     f'<wp:positionV relativeFrom="page"><wp:align>{side}</wp:align></wp:positionV>', xml)
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def cell_vertical_padding_variants():
    for start, side in product((0, 1), ('topMargin', 'bottomMargin', 'insideMargin', 'outsideMargin')):
        seed = f'word-windows-edge-facing-cell-margin-picture-inside-start{start}-mirror0'
        yield f'word-windows-edge-cell-vertical-padding-picture-{side}-start{start}', seed, side


def generate_cell_vertical_padding_pictures(output, fixtures=FIXTURES):
    for name, seed, side in cell_vertical_padding_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml = xml.replace('<w:tblCellMar>', '<w:tblCellMar><w:top w:w="300" w:type="dxa"/>')
        xml = xml.replace('<w:right w:w="600" w:type="dxa"/>',
                          '<w:bottom w:w="450" w:type="dxa"/><w:right w:w="600" w:type="dxa"/>')
        xml = xml.replace('<w:trHeight w:val="960"', '<w:trHeight w:val="1920"')
        xml = xml.replace('<wp:positionH relativeFrom="insideMargin">',
                          '<wp:positionH relativeFrom="margin">')
        vertical = (f'<wp:positionV relativeFrom="{side}"><wp:posOffset>76200</wp:posOffset>'
                    '</wp:positionV>')
        xml = re.sub(r'<wp:positionV\b.*?</wp:positionV>', vertical, xml)
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
