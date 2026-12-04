"""Generate paragraph-relative pictures and pictures aligned in cell padding."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def paragraph_relative_picture_variants():
    for alignment, line, height in product(('top', 'center', 'bottom', 'offset'), (1, 2), (18, 30)):
        if alignment != 'offset' or height == 18:
            yield f'word-windows-edge-text-relative-picture-paragraph-{alignment}-line{line}-height{height}', alignment, line, height


def read_seed(fixtures, name):
    with ZipFile(fixtures / f'{name}.docx') as archive:
        return {item: archive.read(item) for item in archive.namelist()}


def text_relative_picture_seed(fixtures):
    seed = read_seed(fixtures, 'word-windows-edge-vertical-picture-align-inside-page-start1')
    document = seed['word/document.xml'].decode()
    opening = document[:document.index('<w:body>') + len('<w:body>')]
    section = re.search(r'<w:sectPr\b.*?</w:sectPr>', document, re.S)[0]
    anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', document, re.S)[0]
    return seed, opening, section, anchor


LABEL = ('<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr>'
         '<w:t>{}</w:t></w:r>')
DRAWING = '<w:r><w:drawing>{}</w:drawing></w:r>'
PRECEDING = ('<w:p><w:pPr><w:spacing w:after="0"/></w:pPr>'
             + LABEL.format('Before the anchor') + '</w:p>')


def generate_text_relative_pictures(output, fixtures, reference, variants):
    seed, opening, section, anchor = text_relative_picture_seed(fixtures)
    for name, alignment, placement, height in variants():
        parts = seed.copy()
        vertical = ('<wp:posOffset>152400</wp:posOffset>' if alignment == 'offset'
                    else f'<wp:align>{alignment}</wp:align>')
        shaped = re.sub(r'<wp:positionV\b.*?</wp:positionV>',
                        f'<wp:positionV relativeFrom="{reference}">{vertical}</wp:positionV>', anchor)
        shaped = shaped.replace('cy="533400"', 'cy="152400"')
        paragraph = f'<w:p><w:pPr><w:spacing w:after="0" w:line="{height * 20}" w:lineRule="exact"/></w:pPr>'
        for line in (1, 2):
            if line == 2:
                paragraph += '<w:r><w:br/></w:r>'
            paragraph += LABEL.format(f'Anchor line {line}')
            if line == placement:
                paragraph += DRAWING.format(shaped)
        parts['word/document.xml'] = (
            opening + PRECEDING + paragraph + '</w:p>' + section + '</w:body></w:document>'
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_paragraph_relative_pictures(output, fixtures=FIXTURES):
    yield from generate_text_relative_pictures(output, fixtures, 'paragraph', paragraph_relative_picture_variants)


def line_relative_picture_variants():
    for alignment, line, height in product(('top', 'center', 'bottom', 'offset'), (1, 2), (18, 30)):
        if alignment != 'offset' or height == 18:
            yield f'word-windows-edge-text-relative-picture-line-{alignment}-line{line}-height{height}', alignment, line, height


def generate_line_relative_pictures(output, fixtures=FIXTURES):
    yield from generate_text_relative_pictures(output, fixtures, 'line', line_relative_picture_variants)


def character_relative_picture_variants():
    for indent, prefix in product((0, 480), ('zero', 'short', 'long')):
        yield f'word-windows-edge-character-relative-picture-indent{indent}-{prefix}', indent, prefix


def generate_character_relative_pictures(output, fixtures=FIXTURES):
    seed, opening, section, anchor = text_relative_picture_seed(fixtures)
    graphic = re.sub(r'<wp:positionH\b.*?</wp:positionH>',
                     '<wp:positionH relativeFrom="character"><wp:posOffset>152400</wp:posOffset></wp:positionH>',
                     anchor)
    for name, indent, prefix in character_relative_picture_variants():
        parts = seed.copy()
        text = {'zero': '', 'short': 'Alpha', 'long': 'Anchor after several words'}[prefix]
        paragraph = f'<w:p><w:pPr><w:spacing w:after="0"/><w:ind w:left="{indent}"/></w:pPr>'
        paragraph += (LABEL.format(text) if text else '') + DRAWING.format(graphic) + LABEL.format('Tail')
        parts['word/document.xml'] = (opening + PRECEDING + paragraph + '</w:p>' + section + '</w:body></w:document>').encode()
        write(output / f'{name}.docx', parts)
        yield name


def cell_padding_alignment_variants():
    for side, alignment, width in product(('left', 'right', 'inside', 'outside'), ('center', 'right'), ('narrow', 'wide')):
        yield f'word-windows-edge-cell-padding-align-picture-{side}-{alignment}-{width}', side, alignment, width


def generate_cell_padding_alignments(output, fixtures=FIXTURES):
    seed = read_seed(fixtures, 'word-windows-edge-facing-cell-margin-picture-inside-start0-mirror1')
    for name, side, alignment, width in cell_padding_alignment_variants():
        parts = seed.copy()
        document = parts['word/document.xml'].decode()
        horizontal = f'<wp:positionH relativeFrom="{side}Margin"><wp:align>{alignment}</wp:align></wp:positionH>'
        document = re.sub(r'<wp:positionH\b.*?</wp:positionH>', horizontal, document)
        if width == 'narrow':
            document = document.replace('cx="533400"', 'cx="152400"')
        parts['word/document.xml'] = document.encode()
        write(output / f'{name}.docx', parts)
        yield name


WRAPPED_PREFIXES = (
    'Amber green coral violet sapphire ivory',
    'Page layout data requires stable anchor points',
    'Image position follows the end of these words',
    'Anchor alpha beta gamma grouped symbols',
)


def wrapped_text_anchor_variants():
    for narrow, (index, prefix) in product((0, 1), enumerate(WRAPPED_PREFIXES, 1)):
        yield f'word-windows-edge-wrapped-text-anchor-picture-narrow{narrow}-case{index}', narrow, prefix


def generate_wrapped_text_anchor_pictures(output, fixtures=FIXTURES):
    seed, opening, section, anchor = text_relative_picture_seed(fixtures)
    anchor = re.sub(r'<wp:positionH\b.*?</wp:positionH>',
                    '<wp:positionH relativeFrom="character"><wp:posOffset>152400</wp:posOffset></wp:positionH>',
                    anchor)
    anchor = re.sub(r'<wp:positionV\b.*?</wp:positionV>',
                    '<wp:positionV relativeFrom="line"><wp:posOffset>762000</wp:posOffset></wp:positionV>', anchor)
    for name, narrow, prefix in wrapped_text_anchor_variants():
        right = 7200 if narrow else 6000
        parts = seed.copy()
        paragraph = (f'<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/>'
                     f'<w:ind w:left="240" w:right="{right}"/></w:pPr>'
                     + LABEL.format(prefix) + DRAWING.format(anchor) + LABEL.format('Tail') + '</w:p>')
        parts['word/document.xml'] = (opening + PRECEDING + paragraph + section + '</w:body></w:document>').encode()
        write(output / f'{name}.docx', parts)
        yield name
