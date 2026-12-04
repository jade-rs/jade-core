"""Generate native Word fixtures for floating shapes and text box clearances."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_rotated_picture_cases import set_page_offset
from generate_windows_script_cases import write
from generate_windows_square_side_cases import COMPATIBILITY


SEED = 'word-windows-edge-rotated-picture-square-deg0-bare'
SHAPE_NS = 'http://schemas.microsoft.com/office/word/2010/wordprocessingShape'
DRAWING_NS = 'http://schemas.openxmlformats.org/drawingml/2006/main'


def shape_wrap_control_variants():
    anchors = (
        ('square', 'center', 242, (0, 0, 12, 12)),
        ('square', 'left', 166, (0, 12, 18, 6)),
        ('top-bottom', 'center', 242, (12, 0, 0, 0)),
    )
    for (wrap, position, x, anchor), kind, mode in product(
        anchors, ('shape', 'textbox'), (14, 15),
    ):
        name = f'word-windows-edge-{kind}-wrap-distance-{wrap}-{position}-compat{mode}'
        yield name, wrap, x, anchor, {}, kind, mode


def shape_wrap_precedence_variants():
    anchors = (
        ('square', 'conflict', (0, 12, 18, 6), {'T': 24, 'B': 0, 'L': 0, 'R': 24}),
        ('square', 'missing', (0, 12, None, None), {'L': 24, 'R': 0}),
        ('top-bottom', 'conflict', (12, 0, 0, 0), {'T': 0, 'B': 24}),
        ('top-bottom', 'missing', (None, None, 0, 0), {'T': 24, 'B': 12}),
    )
    for (wrap, variant, anchor, local), kind, mode in product(
        anchors, ('shape', 'textbox'), (14, 15),
    ):
        name = f'word-windows-edge-{kind}-wrap-distance-{wrap}-{variant}-compat{mode}'
        yield name, wrap, 242, anchor, local, kind, mode


def shape_contour_vertical_variants():
    for mode, wrap, contour, (top, bottom) in product(
        (14, 15), ('Tight', 'Through'), ('rect', 'triangle'), ((0, 0), (18, 12)),
    ):
        name = f'word-windows-edge-shape-contour-{wrap.lower()}-{contour}-top{top}-bottom{bottom}-compat{mode}'
        yield name, mode, wrap, contour, top, bottom


def shape_contour_contact_variants():
    for wrap, y, offset in product(('tight', 'through'), (138, 156), (-2, -1, 0, 1, 2)):
        name = f'word-windows-edge-shape-contour-contact-{wrap}-y{y}-{offset:+d}twip'
        yield name, wrap, y, offset


def shape_wrap_compat12_variants():
    stems = (
        'shape-wrap-distance-square-conflict', 'textbox-wrap-distance-square-conflict',
        'shape-wrap-distance-square-missing', 'textbox-wrap-distance-square-missing',
        'shape-wrap-distance-top-bottom-conflict', 'textbox-wrap-distance-top-bottom-missing',
        'shape-contour-tight-rect-top18-bottom12', 'shape-contour-through-triangle-top18-bottom12',
    )
    for stem in stems:
        prefix = f'word-windows-edge-{stem}'
        yield f'{prefix}-compat12', f'{prefix}-compat14'


def shape_graphic(kind):
    has_text = kind == 'textbox'
    story = (
        '<wps:txbx><w:txbxContent><w:p><w:pPr><w:spacing w:after="0"/></w:pPr>'
        '<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
        '</w:rPr><w:t>Box text</w:t></w:r></w:p></w:txbxContent></wps:txbx>'
        if has_text else ''
    )
    return (
        f'<a:graphic xmlns:a="{DRAWING_NS}"><a:graphicData uri="{SHAPE_NS}"><wps:wsp>'
        f'<wps:cNvSpPr txBox="{int(has_text)}"/>'
        '<wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1219200" cy="609600"/></a:xfrm>'
        '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
        '<a:solidFill><a:srgbClr val="62BFA2"/></a:solidFill><a:ln><a:noFill/></a:ln>'
        f'</wps:spPr>{story}'
        '<wps:bodyPr lIns="127000" tIns="88900" rIns="127000" bIns="88900" anchor="t">'
        '<a:noAutofit/></wps:bodyPr></wps:wsp></a:graphicData></a:graphic>'
    )


def generate_shape_wrap_distance_cases(output, variants, fixtures=FIXTURES):
    for name, wrap, x, anchor, local, kind, mode in variants():
        parts = read_seed(fixtures, SEED)
        xml = parts['word/document.xml'].decode()
        xml = set_page_offset(xml, 'H', x)
        anchor_attributes = ''.join(
            f' dist{side}="{distance * 12700}"'
            for side, distance in zip('TBLR', anchor) if distance is not None
        )
        xml, count = re.subn(r'(<wp:anchor)(?: dist[TBLR]="[0-9]+"){4}', r'\1' + anchor_attributes, xml)
        assert count == 1
        distance_attributes = ''.join(f' dist{side}="{value * 12700}"' for side, value in local.items())
        wrap_element = (
            f'<wp:wrapSquare wrapText="bothSides"{distance_attributes}/>' if wrap == 'square'
            else f'<wp:wrapTopAndBottom{distance_attributes}/>'
        )
        xml, count = re.subn(r'<wp:wrapSquare\b[^>]*/>', wrap_element, xml)
        assert count == 1
        xml, count = re.subn(r'<a:graphic\b[^>]*>.*?</a:graphic>', shape_graphic(kind), xml, flags=re.S)
        assert count == 1
        parts['word/document.xml'] = xml.encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            assert settings.count(COMPATIBILITY) == 1
            parts['word/settings.xml'] = settings.replace(COMPATIBILITY, COMPATIBILITY.replace(b'="14"', b'="15"'))
        write(output / f'{name}.docx', parts)
        yield name


def generate_shape_contour_vertical_cases(output, fixtures=FIXTURES):
    contours = {
        'rect': ((0, 0), (0, 21600), (21600, 21600), (21600, 0), (0, 0)),
        'triangle': ((10800, 0), (0, 21600), (21600, 21600), (10800, 0)),
    }
    for name, mode, wrap, contour, top, bottom in shape_contour_vertical_variants():
        parts = read_seed(fixtures, SEED)
        xml = set_page_offset(parts['word/document.xml'].decode(), 'H', 242)
        xml, count = re.subn(
            r'distT="[0-9]+" distB="[0-9]+"', f'distT="{top * 12700}" distB="{bottom * 12700}"', xml,
        )
        assert count == 1
        points = ''.join(
            f'<wp:{"start" if index == 0 else "lineTo"} x="{x}" y="{y}"/>'
            for index, (x, y) in enumerate(contours[contour])
        )
        polygon = f'<wp:wrapPolygon edited="1">{points}</wp:wrapPolygon>'
        wrap_element = f'<wp:wrap{wrap} wrapText="bothSides">{polygon}</wp:wrap{wrap}>'
        xml, count = re.subn(r'<wp:wrapSquare\b[^>]*/>', wrap_element, xml)
        assert count == 1
        graphic = shape_graphic('shape').replace('prst="rect"', f'prst="{contour}"')
        xml, count = re.subn(r'<a:graphic\b[^>]*>.*?</a:graphic>', graphic, xml, flags=re.S)
        assert count == 1
        parts['word/document.xml'] = xml.encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            assert settings.count(COMPATIBILITY) == 1
            parts['word/settings.xml'] = settings.replace(COMPATIBILITY, COMPATIBILITY.replace(b'="14"', b'="15"'))
        write(output / f'{name}.docx', parts)
        yield name


def generate_shape_contour_contact_cases(output, fixtures=FIXTURES):
    for name, wrap, y, offset in shape_contour_contact_variants():
        seed = f'word-windows-edge-shape-contour-{wrap}-rect-top18-bottom12-compat15'
        parts = read_seed(fixtures, seed)
        position = y * 12700 + offset * 635
        xml, count = re.subn(
            rb'(<wp:positionV relativeFrom="page"><wp:posOffset>)[0-9]+',
            rb'\g<1>%d' % position, parts['word/document.xml'],
        )
        assert count == 1
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name


def generate_shape_wrap_compat12_cases(output, fixtures=FIXTURES):
    for name, seed in shape_wrap_compat12_variants():
        parts = read_seed(fixtures, seed)
        settings = parts['word/settings.xml']
        assert settings.count(COMPATIBILITY) == 1
        parts['word/settings.xml'] = settings.replace(COMPATIBILITY, COMPATIBILITY.replace(b'="14"', b'="12"'))
        write(output / f'{name}.docx', parts)
        yield name
