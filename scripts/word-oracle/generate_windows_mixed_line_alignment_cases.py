from itertools import product
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

ALIGNMENTS=('top','center','bottom','auto','baseline')
CASES=(('raised-latin', 'auto', 240),('mixed-script','auto',240),
       ('raised-latin','atLeast',520), ('mixed-script','atLeast',520))


def mixed_line_alignment_variants():
    for (content,rule,pitch),alignment in product(CASES,ALIGNMENTS):
        spacing='single' if rule=='auto' else 'minimum-26'
        yield f'word-windows-{content}-{spacing}-align-{alignment}', content, rule, pitch, alignment


def mixed_text(content):
    if content=='mixed-script':
        return ('<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="MS Mincho"/>'
                '<w:sz w:val="36"/><w:lang w:eastAsia="ja-JP"/></w:rPr><w:t>A日bb</w:t></w:r>')
    return (''.join(
        f'<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'
        + ('<w:position w:val="4"/>' if text=='c' else '')
        + f'<w:sz w:val="{size*2}"/></w:rPr><w:t>{text}</w:t></w:r>'
        for text,size in (('A',18),('b',9),('c',9))
    ))


def generate_mixed_line_alignment(output, fixtures=FIXTURES):
    seed='word-windows-text-single-align-baseline'
    for name, content, rule, pitch, alignment in mixed_line_alignment_variants():
        parts=read_seed(fixtures,seed)
        xml=parts['word/document.xml'].decode()
        start=xml.rindex('<w:p>',0,xml.index('Small letters'))
        end=xml.index('</w:p>',start)
        body=(f'<w:p><w:pPr><w:spacing w:after="0" w:line="{pitch}" w:lineRule="{rule}"/>'
              f'<w:textAlignment w:val="{alignment}"/></w:pPr>'+mixed_text(content))
        parts['word/document.xml']=(xml[:start]+body+xml[end:]).encode()
        write(output/(name+'.docx'),parts)
        yield name
