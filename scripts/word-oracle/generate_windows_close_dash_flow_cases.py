"""Generate Word close-dash borders at different flow locations."""
from itertools import product

from generate_windows_close_dash_join_cases import generate_close_dash_sides
from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def close_divider_spacing_variants():
    for outer, width, kind, padding in product(('dashed', 'double'), (8, 16), ('hairline', 'sized'), (0, 6)):
        seed = f'{PREFIX}hairline-join-close-divider-{outer}-size{width}-{kind}'
        yield seed, f'{seed}-space{padding}', padding


def generate_close_divider_spacing(output, fixtures=FIXTURES):
    def change(box, index, padding):
        return update_edge(box, 'between', lambda edge: edge.replace('w:space="4"', f'w:space="{padding}"'))

    yield from generate_variants(output, fixtures, close_divider_spacing_variants, change)


def close_side_column_variants():
    for kind, width, padding in product(('single', 'double'), (8, 16), (0, 4)):
        seed = f'{PREFIX}hairline-{kind}-size{width}-keep-lines-column'
        name = f'{PREFIX}hairline-join-close-side-{kind}-size{width}-space{padding}-column'
        yield seed, name, padding


def generate_close_side_columns(output, fixtures=FIXTURES):
    yield from generate_close_dash_sides(output, fixtures, variants=close_side_column_variants)


if __name__ == '__main__':
    for fixture in generate_close_divider_spacing(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_columns(FIXTURES):
        print(fixture)
