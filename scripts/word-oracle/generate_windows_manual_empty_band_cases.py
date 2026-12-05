"""Generate Windows Word fixtures for empty lines around manual breaks."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

SEED = 'word-windows-edge-mixed-line-spacing-auto-shape-shape-square'


def empty_band_variants():
    for location, face, drawings, mode in product(
        ('inside', 'terminal'), ('inherit', 'arial8', 'arial14'), ('plain', 'pair'), (14, 15),
    ):
        name = f'word-windows-edge-manual-empty-band-{location}-{face}-{drawings}-compat{mode}'
        yield name, location, face, drawings, mode


def replace_second_paragraph(parts, content):
    document = parts['word/document.xml'].decode()
    p_tags = list(re.finditer(r'<w:p(?:\s[^>]*)?>.*?</w:p>', document))
    assert len(p_tags) == 4
    paragraph = p_tags[1]
    updated = content(paragraph[0])
    parts['word/document.xml'] = (document[:paragraph.start()] + updated + document[paragraph.end():]).encode()


def generate_empty_band_cases(output, fixtures=FIXTURES):
    for name, location, face, drawings, mode in empty_band_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            anchors = re.findall(r'<w:r><w:drawing>.*?</w:drawing></w:r>', paragraph)
            assert len(anchors) == 2
            paragraph = re.sub(r'<w:r><w:drawing>.*?</w:drawing></w:r>', '', paragraph)
            tail = paragraph.removesuffix('</w:p>')
            if drawings == 'pair':
                tail += ''.join(drawing.replace('<wp:wrapSquare wrapText="bothSides"/>', '<wp:wrapNone/>')
                                for drawing in anchors)
            properties = ''
            if face != 'inherit':
                halfpoints = 16 if face == 'arial8' else 28
                properties = f'<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="{halfpoints}"/></w:rPr>'
            tail += f'<w:r>{properties}<w:br/></w:r>'
            if location == 'inside':
                tail += LABEL.format('Visible after the empty band')
            return tail + '</w:p>'

        replace_second_paragraph(parts, content)
        if mode == 14:
            settings, count = re.subn(rb'(w:name="compatibilityMode"[^>]*w:val=")15(")', rb'\g<1>14\2',
                                       parts['word/settings.xml'])
            assert count == 1
            parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name


def single_line_shape_variants():
    for rule, wrap, align in product(
        ('exact', 'atLeast', 'auto'), ('none', 'square'), ('top', 'center', 'bottom'),
    ):
        name = f'word-windows-edge-single-line-shape-{rule}-{wrap}-{align}'
        yield name, rule, wrap, align


def generate_single_line_shape_cases(output, fixtures=FIXTURES):
    for name, rule, wrap, align in single_line_shape_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            drawings = list(re.finditer(r'<w:r><w:drawing>.*?</w:drawing></w:r>', paragraph))
            assert len(drawings) == 2
            drawing, companion = drawings
            anchor, count = re.subn(
                r'<wp:positionV\b.*?</wp:positionV>',
                f'<wp:positionV relativeFrom="line"><wp:align>{align}</wp:align></wp:positionV>',
                drawing[0],
            )
            assert count == 1
            if wrap == 'none':
                anchor = anchor.replace('<wp:wrapSquare wrapText="bothSides"/>', '<wp:wrapNone/>')
            return (paragraph[:drawing.start()] + LABEL.format('Anchor on this line') + anchor
                    + paragraph[companion.end():])

        replace_second_paragraph(parts, content)
        spacing = f'w:lineRule="{rule}"'.encode()
        parts['word/document.xml'] = parts['word/document.xml'].replace(b'w:lineRule="auto"', spacing)
        write(output / f'{name}.docx', parts)
        yield name


def lookahead_auto_line_variants():
    for offset in (-24, -20, -18, -16, -15, -14, -12, -10):
        name = f'word-windows-edge-single-line-auto-lookahead-above{-offset}'
        yield name, offset


def generate_lookahead_auto_line_cases(output, fixtures=FIXTURES):
    for name, offset in lookahead_auto_line_variants():
        parts = read_seed(fixtures, 'word-windows-edge-single-line-shape-auto-square-center')
        document = parts['word/document.xml'].decode()
        anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', document)
        assert anchor is not None
        drawing = set_offset('V', 'line', offset, anchor[0])
        parts['word/document.xml'] = (document[:anchor.start()] + drawing + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def single_line_shape_offset_variants():
    for timing, wrap, height, offset in product(('first', 'second'), ('none', 'square'), (12, 42), (-4, 4)):
        direction = 'above' if offset < 0 else 'below'
        name = f'word-windows-edge-single-line-offset-{timing}-{wrap}-height{height}-{direction}'
        yield name, timing, wrap, height, offset


def generate_single_line_shape_offset_cases(output, fixtures=FIXTURES):
    for name, timing, wrap, height, offset in single_line_shape_offset_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            anchors = list(re.finditer(r'<w:r><w:drawing>.*?</w:drawing></w:r>', paragraph))
            assert len(anchors) == 2
            first, companion = anchors
            drawing = set_offset('V', 'line', offset, first[0])
            drawing = drawing.replace('cy="533400"', f'cy="{height * 12700}"')
            if wrap == 'none':
                drawing = drawing.replace('<wp:wrapSquare wrapText="bothSides"/>', '<wp:wrapNone/>')
            before = paragraph[:first.start()]
            label = LABEL.format('Anchor on this line')
            if timing == 'first':
                manual = '<w:r><w:br/></w:r>'
                assert before.endswith(manual)
                before = before.removesuffix(manual) + drawing + manual + label
            else:
                before += label + drawing
            return before + paragraph[companion.end():]

        replace_second_paragraph(parts, content)
        write(output / f'{name}.docx', parts)
        yield name
