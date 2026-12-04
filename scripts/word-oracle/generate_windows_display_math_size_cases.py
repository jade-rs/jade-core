"""Generate left-aligned display equations with three font-size sources."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def display_math_size_variants():
    for source, halfpoints in product(('default-paragraph', 'named-paragraph', 'direct-run'), (19, 21, 24, 28)):
        yield f'word-windows-edge-math-size-{source}-{halfpoints}', source, halfpoints


def generate_display_math_size(output, fixtures=FIXTURES):
    with ZipFile(fixtures / 'floating-inside-outside.docx') as archive:
        seed = {name: archive.read(name) for name in archive.namelist()}
    document = seed['word/document.xml'].decode()
    opening = document[:document.index('<w:body>') + len('<w:body>')]
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    styles = seed['word/styles.xml'].decode()
    normal_style = re.search(r'<w:style\b[^>]* w:styleId="Normal"[^>]*>.*?</w:style>', styles, re.S)[0]
    for name, source, halfpoints in display_math_size_variants():
        parts = seed.copy()
        paragraph_style = ''
        math_properties = ''
        if source == 'default-paragraph':
            inherited_size = '<w:sz w:val="21"/>'
            if normal_style.count(inherited_size) != 1:
                raise ValueError('Expected the seed default paragraph size')
            updated = normal_style.replace(inherited_size, f'<w:sz w:val="{halfpoints}"/>')
            parts['word/styles.xml'] = styles.replace(normal_style, updated, 1).encode()
        elif source == 'named-paragraph':
            named = ('<w:style w:type="paragraph" w:styleId="MathProbe">'
                     '<w:name w:val="Math Probe"/><w:basedOn w:val="Normal"/>'
                     f'<w:rPr><w:sz w:val="{halfpoints}"/></w:rPr></w:style>')
            parts['word/styles.xml'] = styles.replace('</w:styles>', named + '</w:styles>').encode()
            paragraph_style = '<w:pStyle w:val="MathProbe"/>'
        else:
            math_properties = f'<w:rPr><w:sz w:val="{halfpoints}"/></w:rPr>'
        label = ('<w:p><w:pPr><w:spacing w:after="0"/></w:pPr>'
                 '<w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>Equation before page break</w:t></w:r></w:p>')
        equation = (f'<w:p><w:pPr>{paragraph_style}<w:spacing w:after="0"/></w:pPr>'
                    '<m:oMathPara><m:oMathParaPr><m:jc m:val="left"/></m:oMathParaPr>'
                    f'<m:oMath><m:r>{math_properties}<m:t>x+1</m:t></m:r></m:oMath></m:oMathPara></w:p>')
        parts['word/document.xml'] = (opening + label + equation + section + '</w:body></w:document>').encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_display_math_size(FIXTURES):
        print(fixture)
