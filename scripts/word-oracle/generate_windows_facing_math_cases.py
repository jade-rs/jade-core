"""Generate facing paragraphs containing display equations."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def facing_math_variants():
    for start, mirror_margins, mirror_indents in product((0, 1, 2), (0, 1), (0, 1)):
        name = (f'word-windows-edge-facing-display-math-start{start}'
                f'-margin{mirror_margins}-indent{mirror_indents}')
        yield name, start, mirror_margins, mirror_indents


def generate_facing_math(output, fixtures=FIXTURES):
    with ZipFile(fixtures / 'floating-inside-outside.docx') as source:
        seed = {name: source.read(name) for name in source.namelist()}
    document = seed['word/document.xml'].decode()
    opening = document[:document.index('<w:body>') + len('<w:body>')]
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    section = section.replace('w:right="1152"', 'w:right="1440"')
    for name, start, mirror_margins, mirror_indents in facing_math_variants():
        parts = seed.copy()
        body = []
        mirror = '<w:mirrorIndents/>' if mirror_indents else ''
        for page in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if page > 1 else ''
            body.append(f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>'
                        f'<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
                        f'</w:rPr><w:t>Body page {page}</w:t></w:r></w:p>')
            body.append('<w:p><w:pPr><w:spacing w:after="0"/>'
                        f'<w:ind w:left="360" w:right="960"/>{mirror}</w:pPr>'
                        '<m:oMathPara><m:oMathParaPr><m:jc m:val="left"/></m:oMathParaPr>'
                        '<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>')
        numbered = section.replace('<w:cols', f'<w:pgNumType w:start="{start}"/><w:cols', 1)
        parts['word/document.xml'] = (opening + ''.join(body) + numbered + '</w:body></w:document>').encode()
        if mirror_margins:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(
                b'<w:proofState', b'<w:mirrorMargins/><w:proofState', 1,
            )
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_facing_math(FIXTURES):
        print(fixture)
