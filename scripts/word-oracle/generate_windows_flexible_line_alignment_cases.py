from itertools import product
import re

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


def short_picture_baseline_variants():
    for height, alignment in product((4, 8, 12, 16), ('default', 'auto', 'baseline')):
        yield f'word-windows-inline-pair-single-picture-only-{alignment}-{height}', height, alignment


def flexible_picture_font_variants():
    scenarios = (
        ('calibri-short', 'Calibri', 9, 8, 'single'),
        ('arial-short', 'Arial', 16, 14, 'minimum'),
        ('calibri-tall', 'Calibri', 16, 28, 'single'),
        ('arial-tall', 'Arial', 16, 28, 'minimum'),
        ('objects-short', '', 0, 8, 'single'),
        ('objects-tall', '', 0, 28, 'minimum'),
    )
    for (label, font, size, height, mode), alignment in product(scenarios, ('top', 'center', 'bottom')):
        yield (f'word-windows-inline-pair-{mode}-align-{label}-{alignment}',
               font, size, height, mode, alignment)


def generate_picture_line(output, fixtures, cases):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, font, size, height, mode, alignment in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        start = xml.rindex('<w:p>', 0, first.start())
        end = xml.index('</w:p>', alternate.end())
        rule, pitch = ('auto', 240) if mode == 'single' else ('atLeast', 800)
        style = exact_alignment_run_properties(font, size) if size else ''
        props = (f'<w:pPr><w:spacing w:after="0" w:line="{pitch}" w:lineRule="{rule}"/>'
                 + (f'<w:textAlignment w:val="{alignment}"/>' if alignment != 'default' else '')
                 + '</w:pPr>')
        paragraph = '<w:p>' + props
        for index, picture in enumerate((resize(first_inline, height // 2), resize(second_inline, height))):
            if size:
                label = ('Opening ', ' Between ')[index]
                paragraph += f'<w:r>{style}<w:t xml:space="preserve">{label}</w:t></w:r>'
            paragraph += '<w:r>' + picture + '</w:r>'
        if size:
            paragraph += f'<w:r>{style}<w:t xml:space="preserve"> Close</w:t></w:r>'
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def generate_short_picture_baselines(output, fixtures=FIXTURES):
    cases = ((name, '', 0, height, 'single', alignment)
             for name, height, alignment in short_picture_baseline_variants())
    yield from generate_picture_line(output, fixtures, cases)


def generate_flexible_picture_fonts(output, fixtures=FIXTURES):
    yield from generate_picture_line(output, fixtures, flexible_picture_font_variants())


def flexible_picture_page_fit_variants():
    for mode, name, height in (
        ('single', 'calibri-tall-top', 147),
        ('single', 'calibri-tall-center', 147),
        ('single', 'calibri-tall-bottom', 147),
        ('minimum', 'arial-tall-top', 159),
    ):
        seed = f'word-windows-inline-pair-{mode}-align-{name}'
        yield f'{seed}-page-fit', seed, height


def generate_flexible_picture_page_fit(output, fixtures=FIXTURES):
    for name, seed, height in flexible_picture_page_fit_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'(<w:pgSz w:w="12240" w:h=")15840(")',
            lambda match: match[1] + str(height * 20) + match[2],
            xml,
        )
        assert count == 1, name
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name
