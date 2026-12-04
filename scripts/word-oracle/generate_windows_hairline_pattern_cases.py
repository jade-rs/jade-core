"""Generate Windows Word patterned boxes with solid hairline dividers."""
from itertools import product

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants


def same_flow_pattern_variants():
    for pattern, width, kind in product(('dotted', 'dotDash'), (8, 16), ('next', 'lines')):
        seed = f'{PREFIX}hairline-double-size{width}-same-flow-keep-{kind}'
        yield seed, f'{seed}-{pattern.lower()}', pattern


def crossed_flow_pattern_variants():
    for pattern, width, kind, flow in product(
        ('dotted', 'dotDash'), (8, 16), ('next', 'lines'), ('page', 'column'),
    ):
        seed = f'{PREFIX}hairline-double-size{width}-keep-{kind}-{flow}'
        yield seed, f'{seed}-{pattern.lower()}', pattern


def replace_pattern(box, index, pattern):
    return box.replace('w:val="dashed"', f'w:val="{pattern}"')


def generate_same_flow_patterns(output, fixtures=FIXTURES):
    yield from generate_variants(output, fixtures, same_flow_pattern_variants, replace_pattern)


def generate_crossed_flow_patterns(output, fixtures=FIXTURES):
    yield from generate_variants(output, fixtures, crossed_flow_pattern_variants, replace_pattern)


if __name__ == '__main__':
    for fixture in generate_same_flow_patterns(FIXTURES):
        print(fixture)
    for fixture in generate_crossed_flow_patterns(FIXTURES):
        print(fixture)

