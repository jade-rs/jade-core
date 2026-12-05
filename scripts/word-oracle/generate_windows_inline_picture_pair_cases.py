from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_mixed_picture_run_cases import inline_choice_object
from generate_windows_script_cases import write


def two_inline_variants():
    for (first_height, second_height), form, text in product(
        ((8, 28), (28, 8)), ('shared', 'separate'), ('text', 'objects')
    ):
        yield (f'word-windows-inline-pair-exact-{first_height}-{second_height}-{form}-{text}',
               first_height, second_height, form, text)


def shifted_inline_variants():
    for height, position, rule in product((8, 28), (-6, 6), ('exact', 'atLeast')):
        vertical = 'raised' if position > 0 else 'lowered'
        pitch = 'exact' if rule == 'exact' else 'minimum'
        yield f'word-windows-inline-pair-{pitch}-{vertical}-{height}', height, position, rule


def resize(inline, height):
    result, count = re.subn(
        r'(<(?:wp:extent|a:ext) cx="\d+" cy=")\d+(")',
        lambda match: match[1] + str(height * 12700) + match[2],
        inline,
    )
    assert count == 2
    return result


def paragraph_content(xml):
    first = re.search(r'<w:r><w:drawing><wp:inline>.*?</wp:inline></w:drawing></w:r>', xml)
    alternate = re.search(r'<w:r><mc:AlternateContent><mc:Choice Requires="wp14">(.*?)</mc:Choice>.*?</mc:AlternateContent></w:r>', xml)
    assert first is not None and alternate is not None and first.end() < alternate.start()
    first_inline = first[0][len('<w:r>'):-len('</w:r>')]
    second_inline = inline_choice_object('inline', alternate[1], 2, 0, 0)
    return first, alternate, first_inline, second_inline


def generate_two_inline(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, first_height, second_height, form, text in two_inline_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        first_picture, second_picture = resize(first_inline, first_height), resize(second_inline, second_height)
        middle = xml[first.end():alternate.start()]
        if form == 'shared':
            assert middle.startswith('<w:r>') and middle.endswith('</w:r>')
            combined = '<w:r>' + first_picture + (middle[5:-6] if text == 'text' else '') + second_picture + '</w:r>'
        else:
            combined = '<w:r>' + first_picture + '</w:r>' + (middle if text == 'text' else '') + '<w:r>' + second_picture + '</w:r>'
        xml = xml[:first.start()] + combined + xml[alternate.end():]
        if text == 'objects':
            xml, count = re.subn(
                r'<w:r>(?:<w:rPr>.*?</w:rPr>)?<w:t(?: xml:space="preserve")?>(?:Paint order sample line 2| Opening | Closing )</w:t></w:r>',
                '', xml,
            )
            assert count == 3, name
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name


def generate_shifted_inline(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, height, position, rule in shifted_inline_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        ordinary = '<w:r>' + resize(first_inline, 12) + '</w:r>'
        shifted = (f'<w:r><w:rPr><w:position w:val="{position}"/></w:rPr>'
                   + resize(second_inline, height) + '</w:r>')
        xml = xml[:first.start()] + ordinary + xml[first.end():alternate.start()] + shifted + xml[alternate.end():]
        if rule != 'exact':
            paragraph = xml.rindex('<w:p>', 0, first.start())
            xml = xml[:paragraph] + xml[paragraph:].replace('w:lineRule="exact"', f'w:lineRule="{rule}"', 1)
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name


def aligned_inline_variants():
    for alignment, second_height in product(('baseline', 'top', 'center', 'bottom'), (8, 28)):
        yield f'word-windows-inline-pair-exact-align-{alignment}-{second_height}', alignment, second_height


def generate_aligned_inline(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, alignment, second_height in aligned_inline_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        first_picture = '<w:r>' + resize(first_inline, 14) + '</w:r>'
        second_picture = '<w:r>' + resize(second_inline, second_height) + '</w:r>'
        xml = xml[:first.start()] + first_picture + xml[first.end():alternate.start()] + second_picture + xml[alternate.end():]
        paragraph = xml.rindex('<w:p>', 0, first.start())
        close = xml.index('</w:pPr>', paragraph)
        xml = xml[:close] + f'<w:textAlignment w:val="{alignment}"/>' + xml[close:]
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name


def inline_alignment_font_variants():
    sizes = (('Arial', 16, 18), ('Calibri', 9, 32), ('Cambria', 16, 32), ('Times New Roman', 9, 18))
    for (font, size, pitch), alignment in product(sizes, ('top', 'center', 'bottom')):
        family = font.lower().replace(' ', '-')
        yield (f'word-windows-inline-pair-exact-font-{family}-{size}-{pitch}-{alignment}',
               font, size, pitch, alignment)


def exact_text_alignment_variants():
    sizes = (('Arial', 16, 18), ('Calibri', 9, 32))
    for (font, size, pitch), alignment in product(sizes, ('top', 'center', 'bottom')):
        yield (f'word-windows-exact-text-{font.lower()}-{size}-{pitch}-{alignment}',
               font, size, pitch, alignment)


def exact_alignment_run_properties(font, size):
    return (f'<w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/>'
            f'<w:sz w:val="{size * 2}"/></w:rPr>')


def generate_inline_alignment_fonts(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, font, size, pitch, alignment in inline_alignment_font_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first, alternate, first_inline, second_inline = paragraph_content(xml)
        first_picture = '<w:r>' + resize(first_inline, 14) + '</w:r>'
        second_picture = '<w:r>' + resize(second_inline, 28) + '</w:r>'
        xml = (xml[:first.start()] + first_picture + xml[first.end():alternate.start()]
               + second_picture + xml[alternate.end():])
        start = xml.rindex('<w:p>', 0, first.start())
        end = xml.index('</w:p>', start)
        paragraph = xml[start:end]
        paragraph = paragraph.replace('w:line="360"', f'w:line="{pitch * 20}"')
        paragraph = paragraph.replace('</w:pPr>', f'<w:textAlignment w:val="{alignment}"/></w:pPr>')
        style = exact_alignment_run_properties(font, size)
        paragraph = re.sub(r'<w:r>(?:<w:rPr>.*?</w:rPr>)?(<w:t(?:\s|>)[^<]*</w:t>)',
                           lambda match: '<w:r>' + style + match[1], paragraph)
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def generate_exact_text_alignment(output, fixtures=FIXTURES):
    seed = 'word-windows-mixed-picture-inline-inline-alternate-separate'
    for name, font, size, pitch, alignment in exact_text_alignment_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        start = xml.rindex('<w:p>', 0, xml.index('Paint order sample line 2'))
        end = xml.index('</w:p>', start)
        text = ('Portrait text above exact line after wrap with a complete lowercase '
                'descender and picture-free leading text')
        style = exact_alignment_run_properties(font, size)
        paragraph = (f'<w:p><w:pPr><w:spacing w:after="0" w:line="{pitch * 20}" w:lineRule="exact"/>'
                     f'<w:textAlignment w:val="{alignment}"/></w:pPr><w:r>{style}<w:t>{text}</w:t></w:r>')
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name
