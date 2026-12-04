"""Generate paragraph frames aligned to the inside and outside of facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def frame_variants():
    for start, mirror, side in product((0, 1, 2), (0, 1), ('inside', 'outside')):
        name = f'word-windows-edge-facing-paragraph-frame-{side}-start{start}-mirror{mirror}'
        yield name, start, mirror, side


def generate_facing_paragraph_frames(output, fixtures=FIXTURES):
    with ZipFile(fixtures / 'floating-inside-outside.docx') as source:
        seed = {name: source.read(name) for name in source.namelist()}
    document = seed['word/document.xml'].decode()
    start_body = document.index('<w:body>') + len('<w:body>')
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    section = section.replace('w:right="1152"', 'w:right="1440"')
    run = (
        '<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
        '</w:rPr><w:t>{}</w:t></w:r>'
    )
    for name, start, mirror, side in frame_variants():
        parts = seed.copy()
        body = []
        frame = (
            f'<w:framePr w:wrap="none" w:hAnchor="margin" w:vAnchor="page" '
            f'w:xAlign="{side}" w:y="1800" w:w="1440" w:h="400" w:hRule="exact"/>'
        )
        for page in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if page > 1 else ''
            body.append(f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>'
                        + run.format(f'Body page {page}') + '</w:p>')
            body.append(f'<w:p><w:pPr>{frame}<w:spacing w:after="0"/></w:pPr>'
                        + run.format(f'Frame {page}') + '</w:p>')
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
    for fixture in generate_facing_paragraph_frames(FIXTURES):
        print(fixture)
