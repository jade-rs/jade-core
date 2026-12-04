"""Generate vertical Word picture alignment and margin cases."""
from itertools import product
from zipfile import ZipFile
import re

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def vertical_picture_variants():
    for start, reference, side in product((0, 1, 2), ('page', 'margin'), ('inside', 'outside')):
        seed = f'word-windows-edge-facing-picture-align-inside-start{start}-mirror0'
        yield f'word-windows-edge-vertical-picture-align-{side}-{reference}-start{start}', seed, reference, side


def generate_vertical_pictures(output, fixtures=FIXTURES):
    for name, seed, reference, side in vertical_picture_variants():
        with ZipFile(fixtures / f'{seed}.docx') as source:
            parts = {name: source.read(name) for name in source.namelist()}
        xml = parts['word/document.xml'].decode()
        xml = xml.replace('<wp:positionH relativeFrom="margin"><wp:align>inside</wp:align></wp:positionH>',
                          '<wp:positionH relativeFrom="page"><wp:posOffset>3810000</wp:posOffset></wp:positionH>')
        replacement = f'<wp:positionV relativeFrom="{reference}"><wp:align>{side}</wp:align></wp:positionV>'
        xml = re.sub(r'<wp:positionV\b.*?</wp:positionV>', replacement, xml)
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def vertical_picture_rule_variants():
    for start, geometry, kind in product(
        (0, 1), ('low', 'high'),
        ('top', 'center', 'bottom', 'inside', 'outside', 'insideMargin', 'outsideMargin'),
    ):
        seed = f'word-windows-edge-vertical-picture-align-inside-page-start{start}'
        yield f'word-windows-edge-vertical-rule-{kind}-{geometry}-start{start}', seed, geometry, kind


def generate_vertical_picture_rules(output, fixtures=FIXTURES):
    for name, seed, geometry, kind in vertical_picture_rule_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {name: archive.read(name) for name in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        header, footer = (240, 480) if geometry == 'low' else (600, 780)
        for key, value in [('header', header), ('footer', footer), ('top', 1200), ('bottom', 1440)]:
            xml = re.sub(rf'(w:{key}=")\d+(")', lambda match: match[1] + str(value) + match[2], xml, count=1)
        if kind.endswith('Margin'):
            vertical = (f'<wp:positionV relativeFrom="{kind}"><wp:posOffset>152400</wp:posOffset>'
                        '</wp:positionV>')
        else:
            vertical = f'<wp:positionV relativeFrom="page"><wp:align>{kind}</wp:align></wp:positionV>'
        xml = re.sub(r'<wp:positionV\b.*?</wp:positionV>', vertical, xml)
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
