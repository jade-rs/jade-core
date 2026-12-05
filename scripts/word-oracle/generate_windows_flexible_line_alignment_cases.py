from itertools import product

from generate_windows_inline_picture_pair_cases import paragraph_content, resize, exact_alignment_run_properties
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


PITCHES = (('single', 'auto', 240), ('minimum-18', 'atLeast', 360), ('minimum-40', 'atLeast', 800))
ALIGNMENTS = ('baseline', 'top', 'center', 'bottom')


def flexible_picture_variants():
    for (pitch_name, rule, line), alignment, height in product(PITCHES, ALIGNMENTS, (8, 28)):
        yield (f'word-windows-inline-pair-{pitch_name}-align-{alignment}-{height}',
               rule, line, alignment, height)


def flexible_text_variants():
    for (pitch_name, rule, line), alignment in product(PITCHES, ALIGNMENTS):
        yield f'word-windows-text-{pitch_name}-align-{alignment}', rule, line, alignment


def generate_flexible_pictures(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, rule, line, alignment, height in flexible_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        first_picture = '<w:r>' + resize(first_inline, 14) + '</w:r>'
        second_picture = '<w:r>' + resize(second_inline, height) + '</w:r>'
        xml = (xml[:first.start()] + first_picture + xml[first.end():alternate.start()]
               + second_picture + xml[alternate.end():])
        start = xml.rindex('<w:p>', 0, first.start())
        end = xml.index('</w:pPr>', start)
        xml = (xml[:start]
               + f'<w:p><w:pPr><w:spacing w:after="0" w:line="{line}" w:lineRule="{rule}"/>'
               + f'<w:textAlignment w:val="{alignment}"/>'
               + xml[end:])
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name


def generate_flexible_text(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, rule, line, alignment in flexible_text_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        start = xml.rindex('<w:p>', 0, xml.index('Paint order sample line 2'))
        end = xml.index('</w:p>', start)
        short = exact_alignment_run_properties('Calibri', 9)
        tall = exact_alignment_run_properties('Arial', 16)
        paragraph = (f'<w:p><w:pPr><w:spacing w:after="0" w:line="{line}" w:lineRule="{rule}"/>'
                     f'<w:textAlignment w:val="{alignment}"/></w:pPr>'
                     f'<w:r>{short}<w:t xml:space="preserve">Small letters </w:t></w:r>'
                     f'<w:r>{tall}<w:t xml:space="preserve">Large letters </w:t></w:r>'
                     f'<w:r>{short}<w:t>next to each other</w:t></w:r>')
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name
