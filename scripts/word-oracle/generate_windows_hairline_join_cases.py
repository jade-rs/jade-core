"""Generate Word boxes that join hairline and solid paragraph rules."""
from itertools import product
import re

from generate_windows_mixed_paragraph_border_cases import COLOURS
from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def nominal_mixed_join_variants():
    for side, width, spacing in product(('left', 'right'), (8, 16), (0, 4)):
        seed = f'{PREFIX}colour-group-size{width}-space{spacing}'
        name = f'{PREFIX}hairline-join-control-{side}-size{width}-space{spacing}'
        yield seed, name, side


def hairline_solid_side_variants():
    for divider, side, width, spacing in product(('single', 'double'), ('single', 'double'), (8, 16), (0, 4)):
        seed = f'{PREFIX}colour-group-size{width}-space{spacing}'
        name = f'{PREFIX}hairline-join-{divider}-{side}-size{width}-space{spacing}'
        yield seed, name, (divider, side, COLOURS['between'])


def hairline_shared_side_variants():
    for side, width, spacing in product(('left', 'right'), (8, 16), (0, 4)):
        seed = f'{PREFIX}colour-group-size{width}-space{spacing}'
        name = f'{PREFIX}hairline-join-match-{side}-size{width}-space{spacing}'
        yield seed, name, ('double', 'double', COLOURS[side])


def generate_nominal_mixed_joins(output, fixtures=FIXTURES):
    def change(box, index, side):
        return update_edge(box, side, lambda edge: edge.replace('w:val="double"', 'w:val="single"'))

    yield from generate_variants(output, fixtures, nominal_mixed_join_variants, change)


def generate_hairline_solid_joins(output, fixtures=FIXTURES, *, variants=hairline_solid_side_variants):
    def change(box, index, mode):
        divider, kind, colour = mode
        for side in ('left', 'right'):
            box = update_edge(box, side, lambda edge: edge.replace('w:val="double"', f'w:val="{kind}"'))
        return update_edge(box, 'between', lambda edge: re.sub(
            r' w:sz="\d+"', '', edge,
        ).replace('w:val="double"', f'w:val="{divider}"').replace(
            f'w:color="{COLOURS["between"]}"', f'w:color="{colour}"',
        ))

    yield from generate_variants(output, fixtures, variants, change)


def generate_hairline_shared_joins(output, fixtures=FIXTURES):
    yield from generate_hairline_solid_joins(output, fixtures, variants=hairline_shared_side_variants)


if __name__ == '__main__':
    for fixture in generate_nominal_mixed_joins(FIXTURES):
        print(fixture)
    for fixture in generate_hairline_solid_joins(FIXTURES):
        print(fixture)
    for fixture in generate_hairline_shared_joins(FIXTURES):
        print(fixture)
