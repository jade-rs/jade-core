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


if __name__ == '__main__':
    for fixture in generate_border_spacing(FIXTURES):
        print(fixture)

    for fixture in generate_themed_borders(FIXTURES):
        print(fixture)
