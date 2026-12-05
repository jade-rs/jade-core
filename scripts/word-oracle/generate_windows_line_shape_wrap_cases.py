"""Generate Windows Word fixtures for shapes positioned relative to a line."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_manual_empty_band_cases import SEED, replace_second_paragraph
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write


def top_bottom_line_shape_variants(wrap):
    for rule, timing, align in product(
        ('exact', 'auto'), ('first', 'second'), ('top', 'center', 'bottom'),
    ):
        name = f'word-windows-edge-single-line-top-bottom-{rule}-{timing}-{wrap}-{align}'
        yield name, rule, timing, wrap, align


def empty_line_shape_variants():
    for rule, font, align in product(
        ('exact', 'auto'), ('default', 'arial8', 'arial14'), ('top', 'center', 'bottom'),
    ):
        name = f'word-windows-edge-empty-line-shape-{rule}-{font}-{align}'
        yield name, rule, font, align


def drawings_in(paragraph):
    drawings = list(re.finditer(r'<w:r><w:drawing>.*?</w:drawing></w:r>', paragraph))
    assert len(drawings) == 2
    return drawings


def place_line_shape(run, align, wrap):
    anchor, count = re.subn(
        r'<wp:positionV\b.*?</wp:positionV>',
        f'<wp:positionV relativeFrom="line"><wp:align>{align}</wp:align></wp:positionV>',
        run,
    )
    assert count == 1
    authored_wrap = '<wp:wrapSquare wrapText="bothSides"/>'
    assert authored_wrap in anchor
    return anchor.replace(authored_wrap, '<wp:wrapNone/>' if wrap == 'none' else '<wp:wrapTopAndBottom/>')


def generate_top_bottom_line_shape_cases(output, wrap='none', fixtures=FIXTURES):
    for name, rule, timing, wrap, align in top_bottom_line_shape_variants(wrap):
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            first, last = drawings_in(paragraph)
            anchor = place_line_shape(first[0], align, wrap)
            before = paragraph[:first.start()]
            label = LABEL.format('Anchor on this line')
            if timing == 'first':
                manual = '<w:r><w:br/></w:r>'
                assert before.endswith(manual)
                before = before.removesuffix(manual) + anchor + manual + label
            else:
                before += label + anchor
            return before + paragraph[last.end():]

        replace_second_paragraph(parts, content)
        spacing = f'w:lineRule="{rule}"'.encode()
        parts['word/document.xml'] = parts['word/document.xml'].replace(b'w:lineRule="auto"', spacing)
        write(output / f'{name}.docx', parts)
        yield name


def generate_empty_line_shape_cases(output, fixtures=FIXTURES):
    for name, rule, font, align in empty_line_shape_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            first, last = drawings_in(paragraph)
            anchor = place_line_shape(first[0], align, 'none')
            properties = ''
            if font != 'default':
                size = 16 if font == 'arial8' else 28
                properties = f'<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="{size}"/></w:rPr>'
            manual = f'<w:r>{properties}<w:br/></w:r>'
            return paragraph[:first.start()] + anchor + manual + LABEL.format('After the blank line') + paragraph[last.end():]

        replace_second_paragraph(parts, content)
        spacing = f'w:lineRule="{rule}"'.encode()
        parts['word/document.xml'] = parts['word/document.xml'].replace(b'w:lineRule="auto"', spacing)
        write(output / f'{name}.docx', parts)
        yield name


def vertical_wrap_offset_variants():
    for rule, timing, height, clearance in product(
        ('exact', 'auto'), ('first', 'second'), (12, 42), (0, 12),
    ):
        name = f'word-windows-edge-line-top-bottom-offset-{rule}-{timing}-height{height}-clearance{clearance}'
        yield name, rule, timing, height, clearance


def generate_vertical_wrap_offset_cases(output, fixtures=FIXTURES):
    for name, rule, timing, height, clearance in vertical_wrap_offset_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            first, last = drawings_in(paragraph)
            anchor = place_line_shape(first[0], 'top', 'top-bottom')
            anchor = set_offset('V', 'line', -6, anchor)
            anchor = anchor.replace('cy="533400"', f'cy="{height * 12700}"')
            for side in ('T', 'B'):
                anchor = anchor.replace(f'dist{side}="152400"', f'dist{side}="{clearance * 12700}"')
            before = paragraph[:first.start()]
            label = LABEL.format('Anchor on this line')
            if timing == 'first':
                manual = '<w:r><w:br/></w:r>'
                assert before.endswith(manual)
                before = before.removesuffix(manual) + anchor + manual + label
            else:
                before += label + anchor
            return before + paragraph[last.end():]

        replace_second_paragraph(parts, content)
        spacing = f'w:lineRule="{rule}"'.encode()
        parts['word/document.xml'] = parts['word/document.xml'].replace(b'w:lineRule="auto"', spacing)
        write(output / f'{name}.docx', parts)
        yield name
