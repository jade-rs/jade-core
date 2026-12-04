"""Generate Word picture anchors with conflicting or missing wrap distances."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def wrap_distance_variants():
    horizontal_distances = ((0, 0), (0, 24), (24, 0))
    for wrap, mode, (left, right) in product(
        ('tight', 'through'), (14, 15), ((0, 24), (24, 0), (6, 18)),
    ):
        name = f'word-windows-edge-contour-override-{wrap}-l{left}-r{right}-compat{mode}'
        seed = f'word-windows-edge-rotated-contour-{wrap}-compat{mode}-deg30'
        yield 'contour-override', name, seed, wrap.title(), (('L', left), ('R', right)), ''

    for mode, (side, x), (left, right) in product(
        (14, 15), (('left', 252), ('right', 253), ('largest', 252)), horizontal_distances,
    ):
        name = f'word-windows-edge-square-override-{side}-l{left}-r{right}-compat{mode}'
        seed = f'word-windows-edge-square-wrap-side-{side}-x{x}-compat{mode}'
        yield 'square-override', name, seed, 'Square', (('L', left), ('R', right)), ''

    for mode, (side, wrap, x), (left, right) in product(
        (14, 15), (('left', 'through', 96), ('right', 'tight', 235)), horizontal_distances,
    ):
        name = f'word-windows-edge-contour-no-anchor-{side}-l{left}-r{right}-compat{mode}'
        seed = f'word-windows-edge-contour-wrap-side-{wrap}-{side}-x{x}-compat{mode}'
        yield 'contour-no-anchor', name, seed, wrap.title(), (('L', left), ('R', right)), 'LR'

    for (kind, wrap, seed), (form, omitted), (top, bottom) in product(
        (
            ('square', 'Square', 'word-windows-edge-square-wrap-side-left-x252-compat15'),
            ('top-bottom', 'TopAndBottom', 'word-windows-edge-rotated-picture-top-bottom-deg0-bare'),
        ),
        (('explicit', ''), ('missing-top', 'T'), ('missing-bottom', 'B')),
        ((0, 24), (24, 0)),
    ):
        name = f'word-windows-edge-vertical-override-{kind}-{form}-t{top}-b{bottom}'
        yield 'vertical-override', name, seed, wrap, (('T', top), ('B', bottom)), omitted


def generate_picture_distance_precedence_cases(output, fixtures=FIXTURES):
    for group, name, seed, wrap, distances, omitted in wrap_distance_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml']
        for side in omitted:
            xml, count = re.subn(
                rb'(<wp:anchor[^>]*?) dist' + side.encode() + rb'="[0-9]+"', rb'\1', xml,
            )
            assert count == 1
        tag = f'<wp:wrap{wrap}'.encode()
        assert xml.count(tag) == 1
        attributes = ''.join(f' dist{side}="{points * 12700}"' for side, points in distances)
        parts['word/document.xml'] = xml.replace(tag, tag + attributes.encode())
        write(output / f'{name}.docx', parts)
        yield group, name
