"""Generate Windows Word patterned boxes with solid hairline dividers."""
from itertools import product

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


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


def divider_padding_variants():
    for style, padding, flow in product(('single', 'double'), (0, 2, 6), ('same-page', 'next-page')):
        seed = f'{PREFIX}hairline-{style}-size16-keep-lines-page'
        if flow == 'same-page':
            seed = f'{PREFIX}hairline-double-size16-same-flow-keep-lines'
        yield seed, f'{PREFIX}hairline-{style}-between-pad{padding}-{flow}', (style, padding)


def replace_pattern(box, index, pattern):
    return box.replace('w:val="dashed"', f'w:val="{pattern}"')


def generate_same_flow_patterns(output, fixtures=FIXTURES):
    yield from generate_variants(output, fixtures, same_flow_pattern_variants, replace_pattern)


def generate_crossed_flow_patterns(output, fixtures=FIXTURES):
    yield from generate_variants(output, fixtures, crossed_flow_pattern_variants, replace_pattern)


def generate_divider_padding(output, fixtures=FIXTURES):
    def change(box, index, mode):
        style, padding = mode
        return update_edge(box, 'between', lambda edge: edge.replace(
            'w:space="4"', f'w:space="{padding}"',
        ).replace('w:val="double"', f'w:val="{style}"'))

    yield from generate_variants(output, fixtures, divider_padding_variants, change)


if __name__ == '__main__':
    for fixture in generate_same_flow_patterns(FIXTURES):
        print(fixture)
    for fixture in generate_crossed_flow_patterns(FIXTURES):
        print(fixture)
    for fixture in generate_divider_padding(FIXTURES):
        print(fixture)

