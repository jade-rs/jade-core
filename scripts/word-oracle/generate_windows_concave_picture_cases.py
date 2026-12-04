"""Probe Windows Word layout in the opening of a concave wrap contour."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_script_cases import write


def concave_picture_variants():
    for wrap, opening, narrow in product(('tight', 'through'), ('top', 'bottom'), (0, 1)):
        yield (f'word-windows-edge-concave-picture-{wrap}-opening-{opening}-narrow{narrow}',
               f'word-windows-edge-text-anchor-flow-square-narrow{narrow}-case1', wrap, opening)


def generate_concave_pictures(output, fixtures=FIXTURES):
    contour = ((0, 0), (3600, 0), (3600, 14400), (18000, 14400),
               (18000, 0), (21600, 0), (21600, 21600), (0, 21600), (0, 0))
    for name, seed, wrap, opening in concave_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        # Resize both the authored anchor and the DrawingML image geometry.
        xml = xml.replace('cx="533400" cy="533400"', 'cx="2514600" cy="914400"')
        points = [(x, y if opening == 'top' else 21600-y) for x, y in contour]
        start_x, start_y = points[0]
        children = f'<wp:start x="{start_x}" y="{start_y}"/>' + ''.join(
            f'<wp:lineTo x="{x}" y="{y}"/>' for x, y in points[1:]
        )
        tag = 'wrapTight' if wrap == 'tight' else 'wrapThrough'
        old = '<wp:wrapSquare wrapText="bothSides"/>'
        assert xml.count(old) == 1
        xml = xml.replace(old, f'<wp:{tag} wrapText="bothSides">'
                               f'<wp:wrapPolygon edited="1">{children}</wp:wrapPolygon></wp:{tag}>')
        following = ''.join(
            '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
            + LABEL.format(f'Following paragraph {i}: one two three four five six seven eight nine ten')
            + '</w:p>' for i in (6, 7, 8)
        )
        section = xml.index('<w:sectPr')
        parts['word/document.xml'] = (xml[:section] + following + xml[section:]).encode()
        write(output / f'{name}.docx', parts)
        yield name
