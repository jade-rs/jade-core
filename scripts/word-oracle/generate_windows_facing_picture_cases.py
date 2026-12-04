"""Generate Windows Word picture anchors on facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def facing_picture_variants():
    for start, mirror, placement, side in product(
        (0, 1, 2), (0, 1), ('align', 'offset'), ('inside', 'outside'),
    ):
        name = f'word-windows-edge-facing-picture-{placement}-{side}-start{start}-mirror{mirror}'
        yield name, start, mirror, placement, side


def generate_facing_pictures(output, fixtures=FIXTURES):
    with ZipFile(fixtures / 'floating-inside-outside.docx') as source:
        seed = {name: source.read(name) for name in source.namelist()}
    with ZipFile(fixtures / 'image-floating.docx') as picture:
        picture_xml = picture.read('word/document.xml').decode()
        seed['word/media/image1.png'] = picture.read('word/media/image1.png')
    content_types = seed['[Content_Types].xml']
    if b'Extension="png"' not in content_types:
        seed['[Content_Types].xml'] = content_types.replace(
            b'</Types>', b'<Default Extension="png" ContentType="image/png"/></Types>',
        )
    relationships = 'word/_rels/document.xml.rels'
    seed[relationships] = seed[relationships].replace(
        b'</Relationships>',
        b'<Relationship Id="rId91" '
        b'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" '
        b'Target="media/image1.png"/></Relationships>',
    )
    anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', picture_xml, re.S)[0]
    # Place the picture on the renderer's 96 dpi raster grid so the PDF
    # image bounds can verify the anchor within the usual coordinate tolerance.
    anchor = anchor.replace('1766074', '533400').replace('r:embed="rId4"', 'r:embed="rId91"')
    anchor = re.sub(r'<wp:wrapThrough\b.*?</wp:wrapThrough>', '<wp:wrapNone/>', anchor)
    anchor = anchor.replace(
        '<wp:positionV relativeFrom="line"><wp:posOffset>301675',
        '<wp:positionV relativeFrom="page"><wp:posOffset>1143000',
    )
    document = seed['word/document.xml'].decode()
    start_body = document.index('<w:body>') + len('<w:body>')
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    section = section.replace('w:left="1152"', 'w:left="1200"').replace('w:right="1152"', 'w:right="1440"')
    run = (
        '<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
        '</w:rPr><w:t>{}</w:t></w:r>'
    )
    for name, start, mirror, placement, side in facing_picture_variants():
        parts = seed.copy()
        body = []
        if placement == 'align':
            horizontal = f'<wp:positionH relativeFrom="margin"><wp:align>{side}</wp:align></wp:positionH>'
        else:
            horizontal = (f'<wp:positionH relativeFrom="{side}Margin">'
                          '<wp:posOffset>76200</wp:posOffset></wp:positionH>')
        positioned = re.sub(r'<wp:positionH\b.*?</wp:positionH>', horizontal, anchor)
        for page in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if page > 1 else ''
            drawing = positioned.replace('id="1073741825"', f'id="{920 + page}"')
            body.append(f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>'
                        + run.format(f'Body page {page}') + '</w:p>')
            body.append('<w:p><w:r><w:drawing>' + drawing + '</w:drawing></w:r></w:p>')
        numbered_section = section.replace('<w:cols', f'<w:pgNumType w:start="{start}"/><w:cols', 1)
        parts['word/document.xml'] = (
            document[:start_body] + ''.join(body) + numbered_section + '</w:body></w:document>'
        ).encode()
        if mirror:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(
                b'<w:proofState', b'<w:mirrorMargins/><w:proofState', 1,
            )
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_facing_pictures(FIXTURES):
        print(fixture)
