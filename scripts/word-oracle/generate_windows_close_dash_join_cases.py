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


def generate_close_dash_dividers(output, fixtures=FIXTURES):
    def change(box, index, hairline):
        def divider(edge):
            edge = re.sub(r'w:val="[^"]+"', 'w:val="dashSmallGap"', edge)
            return re.sub(r' w:sz="\d+"', '', edge) if hairline else edge

        return update_edge(box, 'between', divider)

    yield from generate_variants(output, fixtures, close_dash_divider_variants, change)

if __name__ == '__main__':
    for fixture in generate_close_dash_dividers(FIXTURES):
        print(fixture)
