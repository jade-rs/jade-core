"""Generate Windows Word specimens for grouped line-relative drawings."""
from itertools import product
import re

from generate_windows_line_shape_wrap_cases import drawings_in
from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_manual_empty_band_cases import replace_second_paragraph
from generate_windows_mixed_drawing_overlap_cases import mixed_drawing_document
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

WRAPS = {
    'none': '<wp:wrapNone/>',
    'square': '<wp:wrapSquare wrapText="bothSides"/>',
    'vertical': '<wp:wrapTopAndBottom/>',
}


def mixed_vertical_wrap_variants():
    companions = (
        ('shape', 'none'), ('shape', 'vertical'),
        ('picture', 'none'), ('picture', 'square'),
    )
    for (companion, other_wrap), timing, rule, flags in product(
        companions, ('same', 'split'), ('exact', 'auto'), ('00', '11'),
    ):
        name = f'word-windows-edge-mixed-line-vertical-{companion}-{other_wrap}-{timing}-{rule}-flags{flags}'
        yield name, companion, 'vertical', other_wrap, timing, rule, flags


def mixed_vertical_wrap_control_variants():
    for companion, timing, rule in product(('shape', 'picture'), ('same', 'split'), ('exact', 'auto')):
        name = f'word-windows-edge-mixed-line-vertical-control-{companion}-{timing}-{rule}'
        yield name, companion, 'square', 'none', timing, rule, '11'


def picture_first_vertical_variants(overlap_flags=('00', '11')):
    companions = (
        ('shape', 'none'), ('shape', 'square'),
        ('picture', 'none'), ('picture', 'vertical'),
    )
    for (companion, other_wrap), timing, rule, flags in product(
        companions, ('same', 'split'), ('exact', 'auto'), overlap_flags,
    ):
        name = f'word-windows-edge-picture-first-vertical-{companion}-{other_wrap}-{timing}-{rule}-flags{flags}'
        yield name, companion, 'vertical', other_wrap, timing, rule, flags


def picture_first_square_controls(timing):
    for companion, rule in product(('shape', 'picture'), ('exact', 'auto')):
        name = f'word-windows-edge-picture-first-vertical-control-{companion}-{timing}-{rule}'
        yield name, companion, 'square', 'none', timing, rule, '11'


def picture_first_square_overlap_variants():
    for other, timing, rule, flags in product(
        ('shape', 'picture'), ('same', 'split'), ('exact', 'auto'), ('00', '01', '10'),
    ):
        name = f'word-windows-edge-picture-first-square-none-{other}-{timing}-{rule}-flags{flags}'
        yield name, other, 'square', 'none', timing, rule, flags


def square_overlap_order_variants(first):
    wrap_pairs = [('none', 'square'), ('square', 'square'), ('none', 'none')]
    other = 'picture' if first == 'shape' else 'shape'
    if first == 'shape':
        wrap_pairs.append(('square', 'none'))
    for (wrap, other_wrap), timing, flags in product(wrap_pairs, ('same', 'split'), ('00', '11')):
        name = f'word-windows-edge-line-overlap-order-{first}-{wrap}-{other}-{other_wrap}-{timing}-{flags}'
        yield name, other, wrap, other_wrap, timing, 'exact', flags


def picture_first_square_offset_variants():
    for companion, timing, rule, offset in product(
        ('shape', 'picture'), ('same', 'split'), ('exact', 'auto'), (6, 12),
    ):
        prefix = f'word-windows-edge-picture-first-vertical-control-{companion}-{timing}-{rule}'
        yield f'{prefix}-offset{offset}', prefix, offset


def generate_picture_first_square_offsets(output, fixtures=FIXTURES):
    for name, seed, offset in picture_first_square_offset_variants():
        parts = read_seed(fixtures, seed)
        document = parts['word/document.xml'].decode()
        first = re.search(r'<wp:anchor\b.*?</wp:anchor>', document)
        assert first is not None
        drawing = set_offset('V', 'line', offset, first[0])
        parts['word/document.xml'] = (document[:first.start()] + drawing + document[first.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_mixed_vertical_wrap_cases(output, variants, fixtures=FIXTURES, *, primary='shape'):
    for name, companion, first_wrap, other_wrap, timing, rule, flags in variants():
        variant = (name, f'{primary}-{companion}', 'none', 'same', flags, (117, 72, 134, 85), 15, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)

        def content(paragraph):
            first, last = drawings_in(paragraph)
            first_anchor = set_offset('V', 'line', 0, first[0]).replace(WRAPS['none'], WRAPS[first_wrap])
            last_anchor = set_offset('V', 'line', 3, last[0]).replace(WRAPS['none'], WRAPS[other_wrap])
            before = paragraph[:first.start()]
            label = LABEL.format('Anchor on this line')
            manual = '<w:r><w:br/></w:r>'
            if timing == 'split':
                before += first_anchor + manual + label + last_anchor
            else:
                before += manual + label + first_anchor + last_anchor
            return before + paragraph[last.end():]

        replace_second_paragraph(parts, content)
        parts['word/document.xml'] = parts['word/document.xml'].replace(
            b'w:lineRule="exact"', f'w:lineRule="{rule}"'.encode(),
        )
        write(output / f'{name}.docx', parts)
        yield name


def short_mixed_wrap_variants():
    for companion, timing, rule, clearance in product(
        ('none', 'vertical'), ('same', 'split'), ('exact', 'auto'), (0, 12),
    ):
        name = f'word-windows-edge-mixed-line-short-vertical-{companion}-{timing}-{rule}-clear{clearance}'
        seed = f'word-windows-edge-mixed-line-vertical-shape-{companion}-{timing}-{rule}-flags00'
        yield name, seed, clearance


def short_picture_first_wrap_variants():
    for (companion, wrap), timing, rule, clearance in product(
        (('shape', 'none'), ('picture', 'vertical')), ('same', 'split'), ('exact', 'auto'), (0, 12),
    ):
        suffix = f'{companion}-{wrap}-{timing}-{rule}'
        name = f'word-windows-edge-short-picture-first-vertical-{suffix}-clear{clearance}'
        seed = f'word-windows-edge-picture-first-vertical-{suffix}-flags00'
        yield name, seed, clearance


def generate_short_mixed_wrap_cases(output, fixtures=FIXTURES, *, variants=short_mixed_wrap_variants):
    for name, seed, clearance in variants():
        parts = read_seed(fixtures, seed)
        document = parts['word/document.xml'].decode()
        first = re.search(r'<wp:anchor\b.*?</wp:anchor>', document)
        assert first is not None
        drawing = first[0].replace('cy="533400"', 'cy="152400"')
        for side in ('T', 'B'):
            drawing = drawing.replace(f'dist{side}="152400"', f'dist{side}="{clearance * 12700}"')
        parts['word/document.xml'] = (document[:first.start()] + drawing + document[first.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name
