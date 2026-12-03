"""Generate Windows Word paragraph cases at visible border and flow boundaries."""
from itertools import product
import re

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def changed_style_variants():
    for pattern, width, side in product(PATTERNS, (8, 16), ('top', 'right')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-size{width}-unmarked-groups'
        replacement = 'dashed' if pattern == 'dotted' else 'dotted'
        yield seed, f'{seed}-changed-{side}-style', (side, replacement)


def generate_changed_styles(output, fixtures=FIXTURES):
    def change(box, index, mode):
        if index != 1:
            return box
        side, replacement = mode
        return update_edge(box, side, lambda edge: re.sub(r'w:val="[^"]+"', f'w:val="{replacement}"', edge))

    yield from generate_variants(output, fixtures, changed_style_variants, change)


if __name__ == '__main__':
    for fixture in generate_changed_styles(FIXTURES):
        print(fixture)

