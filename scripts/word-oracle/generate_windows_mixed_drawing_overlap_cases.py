"""Generate Word fixtures for overlapping floating pictures and shapes."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_overlap_cases import set_overlap
from generate_windows_picture_stack_cases import set_offset, stack_picture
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


def square_drawing_collision_variants():
    locations = (
        ('left-square', (117, 72, 134, 85), 'same'),
        ('right-square', (548, 72, 565, 85), 'same'),
        ('square-separate', (117, 72, 134, 85), 'separate'),
    )
    for pair, (location, positions, paragraphs), mode in product(
        ('picture-shape', 'shape-picture', 'shape-shape'), locations, (14, 15),
    ):
        if paragraphs == 'separate' and pair == 'shape-shape':
            continue
        name = f'word-windows-edge-mixed-collision-{pair}-{location}-flags00-compat{mode}'
        yield name, pair, 'square', paragraphs, '00', positions, mode, (42, 42)


def rotated_mixed_collision_variants():
    for pair, angle, mode in product(('picture-shape', 'shape-picture', 'shape-shape'), (30, 90), (14, 15)):
        name = f'word-windows-edge-mixed-overlap-rotated-{pair}-deg{angle}-compat{mode}'
        index = 0 if pair == 'shape-picture' else 1
        yield name, pair, angle, mode, index


def mixed_drawing_document(fixtures, variant, rotation=None):
    _, pair, wrap, paragraphs, flags, positions, mode, widths = variant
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
        if rotation is not None and index == rotation[0]:
            anchor = anchor.replace('cy="533400"', 'cy="381000"')
            anchor = anchor.replace('<a:xfrm>', f'<a:xfrm rot="{rotation[1] * 60000}">')
        xml = xml[:item.start()] + anchor + xml[item.end():]
    parts['word/document.xml'] = xml.encode()
    if mode == 15:
        settings = parts['word/settings.xml']
        assert settings.count(COMPATIBILITY) == 1
        parts['word/settings.xml'] = settings.replace(COMPATIBILITY, COMPATIBILITY.replace(b'="14"', b'="15"'))
    return parts


def cross_layer_picture_overlap_variants():
    for layers, flags, paragraphs, mode in product(
        ('01', '10'), ('00', '01'), ('same', 'separate'), (14, 15),
    ):
        name = f'word-windows-edge-picture-overlap-layers{layers}-flags{flags}-{paragraphs}-compat{mode}'
        yield name, layers, flags, paragraphs, mode


def generate_cross_layer_picture_overlap_cases(output, fixtures=FIXTURES):
    for name, layers, flags, paragraphs, mode in cross_layer_picture_overlap_variants():
        variant = (name, 'picture-picture', 'none', paragraphs, flags, (117, 72, 134, 85), mode, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        matches = iter(layers)
        document, count = re.subn(
            'behindDoc="0"', lambda _: f'behindDoc="{next(matches)}"', parts['word/document.xml'].decode(),
        )
        assert count == 2, name
        parts['word/document.xml'] = document.encode()
        write(output / f'{name}.docx', parts)
        yield name


def three_picture_overlap_variants():
    locations = (
        ('body', (117, 72, 134, 85, 151, 98), (42, 42, 42)),
        ('right', (533, 72, 550, 85, 567, 87), (42, 42, 42)),
        ('blocked', (4, 72, 23, 75, 550, 85), (270, 550, 62)),
    )
    for (location, positions, widths), wrap, flags, mode in product(
        locations, ('none', 'square'), ('000', '101'), (14, 15),
    ):
        name = f'word-windows-edge-three-picture-overlap-{location}-{wrap}-flags{flags}-compat{mode}'
        yield name, wrap, flags, mode, positions, widths


def generate_three_picture_overlap_cases(output, fixtures=FIXTURES):
    for name, wrap, flags, mode, positions, widths in three_picture_overlap_variants():
        variant = (name, 'picture-picture', wrap, 'same', flags[:2], positions[:4], mode, widths[:2])
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        drawing = r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>'
        _, second = re.finditer(drawing, document)
        prior_width = f'cx="{widths[1] * 12700}" cy="533400"'
        third_width = f'cx="{widths[2] * 12700}" cy="533400"'
        third = stack_picture(second[0], 0, 251659264, 923, positions[4], 'page', positions[5])
        third = set_overlap(third, flags[2]).replace(prior_width, third_width)
        parts['word/document.xml'] = (document[:second.end()] + third + document[second.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_mixed_overlap_cases(output, variants, fixtures=FIXTURES):
    for variant in variants():
        name = variant[0]
        parts = mixed_drawing_document(fixtures, variant)
        write(output / f'{name}.docx', parts)
        yield name


def generate_rotated_mixed_collision_cases(output, fixtures=FIXTURES):
    for name, pair, angle, mode, index in rotated_mixed_collision_variants():
        widths = (54, 42) if index == 0 else (42, 54)
        variant = (name, pair, 'none', 'same', '00', (117, 72, 134, 85), mode, widths)
        parts = mixed_drawing_document(fixtures, variant, rotation=(index, angle))
        write(output / f'{name}.docx', parts)
        yield name
