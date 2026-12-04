"""Generate Word paragraph boxes with different border properties on one paragraph."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_script_cases import write


def border_spacing_variants():
    for pattern, width, mode in product(PATTERNS, (8, 16), ('top-space2', 'right-space6')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-size{width}-unmarked-groups'
        yield seed, f'{seed}-changed-{mode}', mode


def themed_border_variants():
    for pattern, width, mode in product(PATTERNS, (8, 16), ('same-colour', 'stale-fallback', 'different-colour')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-size{width}-unmarked-groups'
        yield seed, f'{seed}-theme-{mode}', mode


def default_width_variants():
    for pattern, width, mode in product(PATTERNS, (8, 16), ('middle', 'all')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-size{width}-unmarked-groups'
        yield seed, f'{seed}-top-width-default-{mode}', mode


def generate_variants(output, fixtures, variants, replace_box):
    for seed, name, mode in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        boxes = list(re.finditer(r'<w:pBdr>(?:(?!</w:pBdr>).)*</w:pBdr>', xml))
        if len(boxes) != 3:
            raise ValueError(f'Expected three bordered paragraphs in {seed}')
        for index, match in reversed(list(enumerate(boxes))):
            new_box = replace_box(match[0], index, mode)
            xml = xml[:match.start()] + new_box + xml[match.end():]
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def update_edge(box, side, update):
    updated, count = re.subn(rf'<w:{side} [^>]*/>', lambda match: update(match[0]), box)
    if count != 1:
        raise ValueError(f'Expected one {side} edge')
    return updated


def generate_border_spacing(output, fixtures=FIXTURES):
    def replace_box(box, index, mode):
        if index != 1:
            return box
        side, space = mode.split('-space')
        return update_edge(box, side, lambda edge: edge.replace('w:space="4"', f'w:space="{space}"'))

    yield from generate_variants(output, fixtures, border_spacing_variants, replace_box)


def generate_themed_borders(output, fixtures=FIXTURES):
    def replace_box(box, index, mode):
        if index != 1:
            return box
        theme = 'accent2' if mode == 'different-colour' else 'accent1'
        fallback = 'EE2233' if mode == 'stale-fallback' else '4F81BD'
        return update_edge(box, 'top', lambda edge: edge.replace(
            'w:color="4F81BD"', f'w:color="{fallback}" w:themeColor="{theme}"',
        ))

    yield from generate_variants(output, fixtures, themed_border_variants, replace_box)


def generate_default_width(output, fixtures=FIXTURES):
    def replace_box(box, index, mode):
        width = '' if mode == 'all' or index == 1 else ' w:sz="4"'
        return update_edge(box, 'top', lambda edge: re.sub(r' w:sz="(?:8|16)"', width, edge))

    yield from generate_variants(output, fixtures, default_width_variants, replace_box)


def extra_default_width_variants():
    for pattern, width, side in product(PATTERNS, (8, 16), ('right', 'between')):
        if side == 'between':
            seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}'
        else:
            seed = f'{PREFIX}pattern-group-{pattern.lower()}-size{width}-unmarked-groups'
        yield seed, f'{seed}-{side}-width-default', (side, pattern)


def generate_extra_default_width(output, fixtures=FIXTURES):
    def replace_box(box, index, mode):
        side, pattern = mode
        def widthless(edge):
            edge = re.sub(r' w:sz="\d+"', '', edge)
            if side == 'between':
                edge = re.sub(r'w:val="[^"]+"', f'w:val="{pattern}"', edge)
            return edge

        return update_edge(box, side, widthless)

    yield from generate_variants(output, fixtures, extra_default_width_variants, replace_box)


def continuous_width_variants(side):
    for style, width in product(('single', 'double'), (8, 16)):
        seed = f'{PREFIX}pattern-group-dashed-size{width}-unmarked-groups'
        yield seed, f'{seed}-{style}-{side}-width-default', (side, style)


def continuous_default_width_variants():
    yield from continuous_width_variants('top')


def right_continuous_width_variants():
    yield from continuous_width_variants('right')


def other_continuous_width_variants():
    for side in ('left', 'bottom'):
        yield from continuous_width_variants(side)


def generate_continuous_width(output, fixtures, variants):
    def replace_box(box, index, mode):
        side, style = mode

        def widthless(edge):
            edge = re.sub(r' w:sz="[0-9]+"', '', edge)
            return re.sub(r'w:val="[^"]+"', f'w:val="{style}"', edge)

        return update_edge(box, side, widthless)

    yield from generate_variants(output, fixtures, variants, replace_box)


def generate_continuous_default_width(output, fixtures=FIXTURES):
    yield from generate_continuous_width(output, fixtures, continuous_default_width_variants)


def generate_right_continuous_width(output, fixtures=FIXTURES):
    yield from generate_continuous_width(output, fixtures, right_continuous_width_variants)


def generate_other_continuous_width(output, fixtures=FIXTURES):
    yield from generate_continuous_width(output, fixtures, other_continuous_width_variants)


def continuous_separator_width_variants():
    for style, width in product(('single', 'double'), (8, 16)):
        seed = f'{PREFIX}pattern-group-dashed-full-size{width}'
        yield seed, f'{seed}-{style}-between-width-default', style


def generate_continuous_separator_width(output, fixtures=FIXTURES):
    def replace_box(box, index, mode):
        def widthless(edge):
            edge = re.sub(r' w:sz="[0-9]+"', '', edge)
            return re.sub(r'w:val="[^"]+"', f'w:val="{mode}"', edge)

        return update_edge(box, 'between', widthless)

    yield from generate_variants(output, fixtures, continuous_separator_width_variants, replace_box)


if __name__ == '__main__':
    for fixture in generate_border_spacing(FIXTURES):
        print(fixture)

    for fixture in generate_themed_borders(FIXTURES):
        print(fixture)
    for fixture in generate_default_width(FIXTURES):
        print(fixture)
    for fixture in generate_extra_default_width(FIXTURES):
        print(fixture)
    for fixture in generate_continuous_default_width(FIXTURES):
        print(fixture)
    for fixture in generate_right_continuous_width(FIXTURES):
        print(fixture)
    for fixture in generate_other_continuous_width(FIXTURES):
        print(fixture)
    for fixture in generate_continuous_separator_width(FIXTURES):
        print(fixture)
