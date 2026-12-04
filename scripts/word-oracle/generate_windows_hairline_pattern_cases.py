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


def generate_divider_padding(output, fixtures=FIXTURES, *, variants=divider_padding_variants):
    def change(box, index, mode):
        style, padding = mode
        space = '' if padding is None else f' w:space="{padding}"'
        return update_edge(box, 'between', lambda edge: edge.replace(
            ' w:space="4"', space,
        ).replace('w:val="double"', f'w:val="{style}"'))

    yield from generate_variants(output, fixtures, variants, change)


def default_padding_variants():
    for style, flow in product(('single', 'double'), ('same-page', 'next-page')):
        seed = f'{PREFIX}hairline-{style}-size16-keep-lines-page'
        if flow == 'same-page':
            seed = f'{PREFIX}hairline-double-size16-same-flow-keep-lines'
        yield seed, f'{PREFIX}hairline-{style}-between-pad-default-{flow}', (style, None)


def generate_default_padding(output, fixtures=FIXTURES):
    yield from generate_divider_padding(output, fixtures, variants=default_padding_variants)


def column_padding_variants():
    for style, width, padding in product(('single', 'double'), (8, 16), (0, 2)):
        seed = f'{PREFIX}hairline-{style}-size{width}-keep-lines-column'
        yield seed, f'{PREFIX}hairline-{style}-size{width}-pad{padding}-next-column', (style, padding)


def explicit_padding_variants():
    for style, width, flow in product(('single', 'double'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}hairline-{style}-size{width}-keep-explicit-{flow}'
        yield seed, f'{PREFIX}hairline-{style}-size{width}-pad0-explicit-{flow}', (style, 0)


def generate_column_padding(output, fixtures=FIXTURES):
    yield from generate_divider_padding(output, fixtures, variants=column_padding_variants)


def generate_explicit_padding(output, fixtures=FIXTURES):
    yield from generate_divider_padding(output, fixtures, variants=explicit_padding_variants)


if __name__ == '__main__':
    for fixture in generate_same_flow_patterns(FIXTURES):
        print(fixture)
    for fixture in generate_crossed_flow_patterns(FIXTURES):
        print(fixture)
    for fixture in generate_divider_padding(FIXTURES):
        print(fixture)
    for fixture in generate_column_padding(FIXTURES):
        print(fixture)
    for fixture in generate_explicit_padding(FIXTURES):
        print(fixture)
    for fixture in generate_default_padding(FIXTURES):
        print(fixture)

