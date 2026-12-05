from itertools import product
import re
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

MODES=('plain','keep-next-before','keep-next-after','keep-lines')
PITCHES=(180,360,480)


def kept_picture_line_variants():
    for mode, pitch, height in product(MODES, PITCHES, (153,172)):
        seed=f'word-windows-inline-pair-auto-{pitch}-align-baseline-28'
        yield f'{seed}-{mode}-page-{height}', seed, mode, height


def generate_kept_picture_lines(output, fixtures=FIXTURES):
    for name, seed, mode, height in kept_picture_line_variants():
        parts=read_seed(fixtures,seed)
        xml=parts['word/document.xml'].decode()
        first=xml.rindex('<w:p>',0,xml.index('Paint order sample line 1'))
        second=xml.rindex('<w:p>',0,xml.index('Paint order sample line 2'))
        end=xml.index('</w:p>',second)
        first_paragraph=xml[first:second]
        second_paragraph=xml[second:end]
        if mode=='keep-next-before':
            first_paragraph=first_paragraph.replace('<w:pPr>','<w:pPr><w:keepNext/>',1)
        if mode=='keep-next-after':
            second_paragraph=second_paragraph.replace('<w:pPr>','<w:pPr><w:keepNext/>',1)
        if mode=='keep-lines':
            second_paragraph=second_paragraph.replace('<w:pPr>','<w:pPr><w:keepLines/><w:widowControl w:val="0"/>',1)
            second_paragraph+='<w:r><w:br/></w:r><w:r><w:t>Continued on the next line</w:t></w:r>'
        xml=xml[:first]+first_paragraph+second_paragraph+xml[end:]
        xml,count=re.subn(r'(<w:pgSz w:w="12240" w:h=")15840(")',lambda m:m[1]+str(height*20)+m[2],xml)
        assert count==1,name
        parts['word/document.xml']=xml.encode()
        write(output/(name+'.docx'),parts)
        yield name



def is_keep_lines_regression(case):
    _, seed, mode, height = case
    return mode == 'keep-lines' and ('-auto-360-' in seed or ('-auto-480-' in seed and height == 153))
