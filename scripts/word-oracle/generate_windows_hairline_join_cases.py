"""Generate Word boxes that join hairline and solid paragraph rules."""
from itertools import product

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def nominal_mixed_join_variants():
    for side, width, spacing in product(('left', 'right'), (8, 16), (0, 4)):
        seed = f'{PREFIX}colour-group-size{width}-space{spacing}'
        name = f'{PREFIX}hairline-join-control-{side}-size{width}-space{spacing}'
        yield seed, name, side


def generate_nominal_mixed_joins(output, fixtures=FIXTURES):
    def change(box, index, side):
        return update_edge(box, side, lambda edge: edge.replace('w:val="double"', 'w:val="single"'))

    yield from generate_variants(output, fixtures, nominal_mixed_join_variants, change)


if __name__ == '__main__':
    for fixture in generate_nominal_mixed_joins(FIXTURES):
        print(fixture)
