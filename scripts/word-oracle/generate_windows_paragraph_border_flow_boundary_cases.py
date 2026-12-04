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


def patterned_hairline_flow_variants():
    for pattern, width, flow in product(('dashed', 'dotted'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-{pattern}-full-size{width}-matching-divider-automatic-{flow}'
        yield seed, f'{PREFIX}hairline-divider-{pattern}-size{width}-{flow}', None


def generate_hairline_flow(output, fixtures=FIXTURES, *, variants=patterned_hairline_flow_variants):
    def change(box, index, style):
        def omit_width(edge):
            edge = re.sub(r' w:sz="[0-9]+"', '', edge)
            if style is not None:
                edge = re.sub(r'w:val="[^"]+"', f'w:val="{style}"', edge)
            return edge

        return update_edge(box, 'between', omit_width)

    yield from generate_variants(output, fixtures, variants, change)


def shared_colour_hairline_variants():
    for indent, width, space in product(('flush', 'indent'), (8, 16), (0, 4)):
        seed = f'{PREFIX}double-separator-double-box-{indent}-size{width}-space{space}'
        yield seed, f'{seed}-hairline-between', None


def generate_shared_colour_hairlines(output, fixtures=FIXTURES):
    yield from generate_hairline_flow(output, fixtures, variants=shared_colour_hairline_variants)


def solid_hairline_flow_variants():
    for style, width, flow in product(('single', 'double'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-dashed-full-size{width}-automatic-{flow}'
        yield seed, f'{PREFIX}hairline-divider-{style}-size{width}-{flow}', style


def generate_solid_hairline_flow(output, fixtures=FIXTURES):
    yield from generate_hairline_flow(output, fixtures, variants=solid_hairline_flow_variants)


def explicit_hairline_flow_variants():
    for style, width, flow in product(('single', 'double'), (8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-dashed-full-size{width}-explicit-{flow}'
        yield seed, f'{PREFIX}hairline-divider-{style}-size{width}-explicit-{flow}', style


def generate_explicit_hairline_flow(output, fixtures=FIXTURES):
    yield from generate_hairline_flow(output, fixtures, variants=explicit_hairline_flow_variants)


if __name__ == '__main__':
    for fixture in generate_changed_styles(FIXTURES):
        print(fixture)

    for fixture in generate_hairline_flow(FIXTURES):
        print(fixture)
    for fixture in generate_shared_colour_hairlines(FIXTURES):
        print(fixture)
    for fixture in generate_solid_hairline_flow(FIXTURES):
        print(fixture)
    for fixture in generate_explicit_hairline_flow(FIXTURES):
        print(fixture)
