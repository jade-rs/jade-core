"""Generate fixed-size DrawingML text boxes positioned on facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def facing_textbox_variants():
    for start, mirror, placement, side in product(
        (0, 1, 2), (0, 1), ('align', 'offset'), ('inside', 'outside'),
    ):
        name = f'word-windows-edge-facing-drawing-{placement}-{side}-start{start}-mirror{mirror}'
        yield name, start, mirror, placement, side


def generate_facing_textboxes(output, fixtures=FIXTURES):
    with ZipFile(fixtures / 'floating-inside-outside.docx') as source:
        seed = {name: source.read(name) for name in source.namelist()}
    document = seed['word/document.xml'].decode()
    start_body = document.index('<w:body>') + len('<w:body>')
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    section = section.replace('w:right="1152"', 'w:right="1440"')
    anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', document, re.S)[0]
    anchor = anchor.replace('<a:graphic>', '<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">')
    anchor = anchor.replace('1371600', '558800').replace('640080', '381000')
    anchor = anchor.replace(
        '<wp:positionV relativeFrom="paragraph"><wp:posOffset>0',
        '<wp:positionV relativeFrom="page"><wp:posOffset>1143000',
    ).replace('prst="roundRect"', 'prst="rect"')
    run = (
        '<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
        '</w:rPr><w:t>{}</w:t></w:r>'
    )
    for name, start, mirror, placement, side in facing_textbox_variants():
        parts = seed.copy()
        if placement == 'align':
            horizontal = f'<wp:positionH relativeFrom="margin"><wp:align>{side}</wp:align></wp:positionH>'
        else:
            horizontal = (f'<wp:positionH relativeFrom="{side}Margin">'
                          '<wp:posOffset>76200</wp:posOffset></wp:positionH>')
        positioned = re.sub(r'<wp:positionH\b.*?</wp:positionH>', horizontal, anchor)
        body = []
        for page in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if page > 1 else ''
            body.append(f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>'
                        + run.format(f'Body page {page}') + '</w:p>')
            drawing = positioned.replace('ODD_INSIDE', f'Box {page}').replace('id="920"', f'id="{920 + page}"')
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
    for fixture in generate_facing_textboxes(FIXTURES):
        print(fixture)
