"""Generate Word fixtures for overlapping floating pictures and shapes."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_overlap_cases import set_overlap
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write
from generate_windows_shape_wrap_distance_cases import shape_graphic
from generate_windows_square_side_cases import COMPATIBILITY


def mixed_overlap_control_variants():
    for pair, wrap, paragraphs in product(
        ('picture-shape', 'shape-picture', 'shape-shape'), ('none', 'square'), ('same', 'separate'),
    ):
        name = f'word-windows-edge-mixed-overlap-{pair}-{wrap}-{paragraphs}-flags11'
        yield name, pair, wrap, paragraphs, '11', (117, 72, 134, 85), 14, (42, 42)


def mixed_overlap_collision_variants():
    locations = (('left', (117, 72, 134, 85)), ('right', (548, 72, 565, 85)))
    for pair, flags, (location, positions), mode in product(
        ('picture-shape', 'shape-picture', 'shape-shape'), ('00', '01', '10'), locations, (14, 15),
    ):
        name = f'word-windows-edge-mixed-collision-{pair}-{location}-flags{flags}-compat{mode}'
        yield name, pair, 'none', 'same', flags, positions, mode, (42, 42)
    for pair, mode in product(('picture-shape', 'shape-picture'), (14, 15)):
        name = f'word-windows-edge-mixed-collision-{pair}-none-separate-flags00-compat{mode}'
        yield name, pair, 'none', 'separate', '00', (117, 72, 134, 85), mode, (42, 42)


def overlap_page_edge_variants():
    locations = (
        ('right', (548, 72, 565, 85), (42, 42)),
        ('both-sides-blocked', (4, 72, 20, 85), (550, 85)),
    )
    for pair, (location, positions, widths), mode in product(
        ('picture-picture', 'picture-shape', 'shape-picture', 'shape-shape'), locations, (14, 15),
    ):
        name = f'word-windows-edge-drawing-overlap-{pair}-{location}-compat{mode}'
        yield name, pair, 'none', 'same', '00', positions, mode, widths


def generate_mixed_overlap_cases(output, variants, fixtures=FIXTURES):
    for name, pair, wrap, paragraphs, flags, positions, mode, widths in variants():
        seed = f'word-windows-edge-picture-stack-behind0-tie-fixed-first-{paragraphs}'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2
        kinds = pair.split('-')
        for index in (1, 0):
            item = anchors[index]
            x, y = positions[2 * index:2 * index + 2]
            anchor = set_overlap(item[0], flags[index])
            anchor = set_offset('H', 'page', x, set_offset('V', 'page', y, anchor))
            if wrap == 'square':
                assert '<wp:wrapNone/>' in anchor
                anchor = anchor.replace('<wp:wrapNone/>', '<wp:wrapSquare wrapText="bothSides"/>')
            if kinds[index] == 'shape':
                graphic = shape_graphic('shape').replace('cx="1219200" cy="609600"', 'cx="533400" cy="533400"')
                if index == 1:
                    graphic = graphic.replace('62BFA2', 'B96343')
                anchor, count = re.subn(r'<a:graphic\b[^>]*>.*?</a:graphic>', graphic, anchor)
                assert count == 1
            anchor = anchor.replace('cx="533400" cy="533400"', f'cx="{widths[index] * 12700}" cy="533400"')
            xml = xml[:item.start()] + anchor + xml[item.end():]
        parts['word/document.xml'] = xml.encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            assert settings.count(COMPATIBILITY) == 1
            parts['word/settings.xml'] = settings.replace(COMPATIBILITY, COMPATIBILITY.replace(b'="14"', b'="15"'))
        write(output / f'{name}.docx', parts)
        yield name
