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
