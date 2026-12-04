"""Generate Word picture fixtures with tight and through wrap contours."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_script_cases import write


def contour_picture_variants():
    for wrap, case, narrow in product(('tight', 'through'), (1, 2), (0, 1)):
        yield (f'word-windows-edge-text-anchor-flow-{wrap}-narrow{narrow}-case{case}',
               f'word-windows-edge-text-anchor-flow-square-narrow{narrow}-case{case}', wrap, None)
    for wrap, top, bottom in product(('tight', 'through'), (0, 24), (0, 24)):
        yield (f'word-windows-edge-contour-distance-{wrap}-top{top}-bottom{bottom}',
               'word-windows-edge-text-anchor-flow-square-narrow1-case1', wrap, (top, bottom))


def generate_contour_pictures(output, fixtures=FIXTURES):
    polygon = ('<wp:wrapPolygon edited="1"><wp:start x="0" y="0"/>'
               '<wp:lineTo x="21600" y="0"/><wp:lineTo x="21600" y="21600"/>'
               '<wp:lineTo x="0" y="21600"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon>')
    for name, seed, wrap, distances in contour_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        old = '<wp:wrapSquare wrapText="bothSides"/>'
        tag = 'wrapTight' if wrap == 'tight' else 'wrapThrough'
        assert xml.count(old) == 1
        xml = xml.replace(old, f'<wp:{tag} wrapText="bothSides">{polygon}</wp:{tag}>')
        if distances:
            for side, distance in zip(('T', 'B'), distances):
                xml = re.sub(rf'dist{side}="152400"', f'dist{side}="{distance * 12700}"', xml, count=1)
            following = ''.join(
                '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                + LABEL.format(f'Following paragraph {i}: one two three four five six seven eight nine ten')
                + '</w:p>' for i in (6, 7, 8)
            )
            section = xml.index('<w:sectPr')
            xml = xml[:section] + following + xml[section:]
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
