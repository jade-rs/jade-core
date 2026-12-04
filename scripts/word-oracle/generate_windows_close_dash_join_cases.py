"""Generate paragraph dividers and sides with Word's close dash pattern."""
from itertools import product
import re

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def close_dash_divider_variants():
    for surround, width, hairline in product(('dashed', 'double'), (8, 16), (False, True)):
        if surround == 'dashed':
            seed = f'{PREFIX}pattern-group-dashed-full-size{width}'
        else:
            seed = f'{PREFIX}colour-group-size{width}-space4'
        suffix = 'hairline' if hairline else 'sized'
        name = f'{PREFIX}hairline-join-close-divider-{surround}-size{width}-{suffix}'
        yield seed, name, hairline


def close_dash_side_variants():
    for divider, width, spacing in product(('single', 'double'), (8, 16), (0, 4)):
        seed = f'{PREFIX}hairline-{divider}-size{width}-keep-lines-page'
        name = f'{PREFIX}hairline-join-close-side-{divider}-size{width}-space{spacing}'
        yield seed, name, spacing


def generate_close_dash_dividers(output, fixtures=FIXTURES):
    def change(box, index, hairline):
        def divider(edge):
            edge = re.sub(r'w:val="[^"]+"', 'w:val="dashSmallGap"', edge)
            return re.sub(r' w:sz="\d+"', '', edge) if hairline else edge

        return update_edge(box, 'between', divider)

    yield from generate_variants(output, fixtures, close_dash_divider_variants, change)


def generate_close_dash_sides(output, fixtures=FIXTURES, *, variants=close_dash_side_variants):
    def change(box, index, spacing):
        for side in ('left', 'right'):
            box = update_edge(box, side, lambda edge: edge.replace('w:val="dashed"', 'w:val="dashSmallGap"'))
        return update_edge(box, 'between', lambda edge: edge.replace('w:space="4"', f'w:space="{spacing}"'))

    yield from generate_variants(output, fixtures, variants, change)


def close_side_spacing_variants():
    for width, padding in product((8, 16), (1, 2, 3, 6)):
        seed = f'{PREFIX}hairline-double-size{width}-keep-lines-page'
        name = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}'
        yield seed, name, padding


def generate_close_side_spacing(output, fixtures=FIXTURES):
    yield from generate_close_dash_sides(output, fixtures, variants=close_side_spacing_variants)


if __name__ == '__main__':
    for generate in (generate_close_dash_dividers, generate_close_dash_sides, generate_close_side_spacing):
        for fixture in generate(FIXTURES):
            print(fixture)
