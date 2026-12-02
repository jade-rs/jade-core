"""Generate `textbox-autofit.docx`: Word's "Resize shape to fit text".

After a title paragraph, three DrawingML text boxes and one VML text box
hold the same two lines:
- `a:spAutoFit` saved a line too short (wrapTopAndBottom, so the text after
  it moves with the fitted height);
- `a:spAutoFit` saved far too tall;
- `a:noAutofit` saved a line too short, the control that keeps its height;
- VML `mso-fit-shape-to-text:t` saved a line too short.
The saved extents are deliberately stale: Word recomputes the fitted height
when it lays the document out.
"""
import hashlib
from pathlib import Path
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
SOURCE_SHA256 = '7c2ad3adaf87e95b66a0c828b232f82de341c18dad7a3c58f13a6c019e93a33d'
WIDTH_EMU = 2286000
SHORT_EMU = 228600
TALL_EMU = 1828800
STORY = ''.join(f'<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>'
                for text in ('Resize shape to fit text', 'Second line'))


def drawing(shape_id, name, top_emu, height_emu, autofit, wrap, *, story=STORY):
    return (
        '<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" '
        f'simplePos="0" relativeHeight="{shape_id}" behindDoc="0" locked="0" '
        'layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/>'
        '<wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH>'
        f'<wp:positionV relativeFrom="page"><wp:posOffset>{top_emu}</wp:posOffset></wp:positionV>'
        f'<wp:extent cx="{WIDTH_EMU}" cy="{height_emu}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>'
        f'{wrap}<wp:docPr id="{shape_id}" name="{name}"/><wp:cNvGraphicFramePr/>'
        '<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
        '<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">'
        '<wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">'
        '<wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/>'
        f'<a:ext cx="{WIDTH_EMU}" cy="{height_emu}"/></a:xfrm>'
        '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFFFFF"/>'
        '</a:solidFill><a:ln w="6350"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln>'
        f'</wps:spPr><wps:txbx><w:txbxContent>{story}</w:txbxContent></wps:txbx>'
        '<wps:bodyPr rot="0" vert="horz" wrap="square" lIns="91440" tIns="45720" '
        f'rIns="91440" bIns="45720" anchor="t">{autofit}</wps:bodyPr></wps:wsp>'
        '</a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>'
    )


def vml(top_pt, height_pt, *, story=STORY):
    return (
        '<w:r><w:pict><v:shape id="Text Box 4" o:spid="_x0000_s1028" type="#_x0000_t202" '
        f'style="position:absolute;margin-left:0;margin-top:{top_pt}pt;width:180pt;'
        f'height:{height_pt}pt;z-index:4;mso-position-horizontal-relative:margin;'
        'mso-position-vertical-relative:page" fillcolor="white" strokeweight=".5pt">'
        '<v:textbox style="mso-fit-shape-to-text:t" inset="7.2pt,3.6pt,7.2pt,3.6pt">'
        f'<w:txbxContent>{story}</w:txbxContent></v:textbox></v:shape></w:pict></w:r>'
    )


def main():
    fixtures = ROOT / 'public/fixtures'
    source = fixtures / 'blank.docx'
    if hashlib.sha256(source.read_bytes()).hexdigest() != SOURCE_SHA256:
        raise ValueError('blank.docx changed')
    with ZipFile(source) as archive:
        parts = {name: archive.read(name) for name in archive.namelist()
                 if not name.endswith('/')}
    text = parts['word/document.xml'].decode()
    namespaces = ('xmlns:v="urn:schemas-microsoft-com:vml" '
                  'xmlns:o="urn:schemas-microsoft-com:office:office" ')
    if text.count('<w:document ') != 1 or text.count('<w:body><w:p></w:p>') != 1:
        raise ValueError('blank.docx structure changed')
    top = 914400
    # Text comes first, as in a document someone typed: the release audit
    # types at the start of the first paragraph and expects that character
    # before all of the document's text.
    body = (
        '<w:p><w:r><w:t>Resize shape to fit text</w:t></w:r></w:p>'
        '<w:p>'
        + drawing(1, 'Fit short', top, SHORT_EMU, '<a:spAutoFit/>', '<wp:wrapTopAndBottom/>')
        + '<w:r><w:t>Short box host</w:t></w:r></w:p>'
        '<w:p><w:r><w:t>Text after the short box</w:t></w:r></w:p>'
        '<w:p>'
        + drawing(2, 'Fit tall', top * 3, TALL_EMU, '<a:spAutoFit/>', '<wp:wrapNone/>')
        + '<w:r><w:t>Tall box host</w:t></w:r></w:p>'
        '<w:p>'
        + drawing(3, 'Control', top * 6, SHORT_EMU, '<a:noAutofit/>', '<wp:wrapNone/>')
        + '<w:r><w:t>Control host</w:t></w:r></w:p>'
        '<w:p>' + vml(504, 18) + '<w:r><w:t>VML host</w:t></w:r></w:p>'
    )
    text = text.replace('<w:document ', '<w:document ' + namespaces)
    text = text.replace('<w:body><w:p></w:p>', '<w:body>' + body)
    parts['word/document.xml'] = text.encode()
    write(fixtures / 'textbox-autofit.docx', parts)
    print('Generated textbox-autofit.docx')


if __name__ == '__main__':
    main()
