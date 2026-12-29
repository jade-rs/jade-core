from itertools import product
import re
from xml.sax.saxutils import escape

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

BORDER_INK = '174D81'
BORDER = '<w:{0} w:val="single" w:sz="8" w:space="{1}" w:color="{2}"/>'


def bordered_picture_variants():
    for mode, pitch, height in product(
        ('bottom', 'box', 'join-before', 'join-after'), (360, 480), (147, 153, 163, 173)
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-baseline-28'
        yield f'{seed}-border-{mode}-page-{height}', seed, mode, height


def aligned_picture_border_variants():
    for (pitch, alignment), mode, height in product(
        ((180, 'bottom'), (276, 'baseline'), (360, 'center'), (480, 'top')),
        ('bottom', 'box', 'join-after'), (147, 161, 178),
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-28'
        yield f'{seed}-border-{mode}-page-{height}', seed, mode, height


def picture_border_padding_variants(space):
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, height in product(('bottom', 'box', 'join-before', 'join-after'), (151, 156, 172)):
        yield f'{seed}-border-{mode}-space-{space}-page-{height}', seed, mode, height


def kept_picture_border_variants():
    for mode, pitch, height in product(
        ('bottom', 'box', 'join-before', 'join-after'), (360, 480), (153, 172, 190),
    ):
        base = f'word-windows-inline-pair-auto-{pitch}-align-baseline-28'
        yield f'{base}-keep-lines-border-{mode}-page-{height}', f'{base}-keep-lines-page-153', mode, height


def keep_next_picture_border_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for position, height in product(('before', 'after'), (153, 163, 173, 190)):
        mode = f'join-{position}'
        seed = f'{base}-keep-next-{position}-page-153'
        yield f'{base}-keep-next-border-{mode}-page-{height}', seed, mode, height


def small_picture_border_variants():
    for (pitch, align), mode, height in product(
        ((360, 'center'), (480, 'baseline')), ('bottom', 'box', 'join-before', 'join-after'), (146, 157, 172),
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{align}-8'
        yield f'{seed}-border-{mode}-page-{height}', seed, mode, height


def column_picture_border_variants(layout, heights=(147, 153, 163, 173, 190)):
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, height in product(('bottom', 'box', 'join-before', 'join-after'), heights):
        yield f'{seed}-border-{mode}-{layout}-page-{height}', seed, mode, height


UNEQUAL_PICTURE_COLUMN_WIDTHS = {
    'narrow-wide': (4440, 7440),
    'wide-narrow': (7440, 4440),
    'narrow-medium': (4440, 4560),
}


THREE_UNEQUAL_PICTURE_COLUMN_WIDTHS = {
    'three-narrow-medium': (4440, 4560, 4620),
    'three-narrow-wide': (4440, 7440, 4560),
    'three-wide-narrow': (7440, 4440, 4560),
}


def three_unequal_picture_column_variants(*, controls):
    for layout, widths in THREE_UNEQUAL_PICTURE_COLUMN_WIDTHS.items():
        for case in column_picture_border_variants(layout, (147, 163, 173, 190)):
            _, _, mode, height = case
            if layout == 'three-wide-narrow':
                matches = height >= 163
            elif layout == 'three-narrow-wide':
                matches = (mode == 'bottom' and height in (163, 173)
                           or mode == 'join-before' and height >= 163)
            else:
                matches = (mode == 'bottom' and height == 173
                           or mode == 'join-before' and height >= 173)
            if matches == controls:
                yield case, widths


LAST_WIDE_PICTURE_COLUMN_WIDTHS = (4440, 4560, 7440)


def last_wide_picture_column_variants():
    for case in column_picture_border_variants('three-last-wide', (147, 163, 173, 190)):
        yield case, LAST_WIDE_PICTURE_COLUMN_WIDTHS


def three_unequal_picture_column_boundary_variants():
    layouts = (*THREE_UNEQUAL_PICTURE_COLUMN_WIDTHS.items(), ('three-last-wide', LAST_WIDE_PICTURE_COLUMN_WIDTHS))
    for layout, widths in layouts:
        for case in column_picture_border_variants(layout, (166, 182)):
            if case[2] in ('box', 'join-after'):
                yield case, widths


def unequal_picture_column_variants(*, controls):
    for layout, widths in UNEQUAL_PICTURE_COLUMN_WIDTHS.items():
        for case in column_picture_border_variants(layout, (147, 153, 173, 190)):
            _, _, mode, height = case
            if layout == 'wide-narrow':
                matches = height >= 173 or (mode == 'bottom' and height == 153)
            else:
                matches = (mode == 'join-before' and height >= 173
                           or mode == 'bottom' and (height == 173 or (layout == 'narrow-wide' and height == 153)))
            if matches == controls:
                yield case, widths


def unequal_picture_column_boundary_variants():
    for layout, widths in UNEQUAL_PICTURE_COLUMN_WIDTHS.items():
        for case in column_picture_border_variants(layout, (160, 166, 182)):
            yield case, widths


def unequal_picture_column_split_variants():
    for layout in ('narrow-wide', 'narrow-medium'):
        for name, seed, mode, height in column_picture_border_variants(layout, (147, 166)):
            if mode != 'bottom':
                name = name.replace(f'-{layout}-page-', f'-{layout}-split-page-')
                yield (name, seed, mode, height), UNEQUAL_PICTURE_COLUMN_WIDTHS[layout]


AUTHORED_PICTURE_COLUMN_WIDTHS = {'equal': None, 'stepped': (4440, 4560, 7440)}


def authored_picture_column_variants(*, controls):
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for where, layout, mode, height in product(
        ('leading', 'between', 'closing'), AUTHORED_PICTURE_COLUMN_WIDTHS,
        ('bottom', 'box', 'join-before', 'join-after'), (168, 205),
    ):
        matches = height == 168 and (
            where != 'leading' and mode == 'join-before' or where == 'closing' and mode == 'bottom'
        )
        if matches == controls:
            name = f'{seed}-border-{mode}-{layout}-column-break-{where}-page-{height}'
            yield (name, seed, mode, height), AUTHORED_PICTURE_COLUMN_WIDTHS[layout], where


def authored_picture_column_flow_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for layout, widths, heights in (
        ('wide-start', (7440, 4440, 4560), (168, 205)),
        ('stepped', AUTHORED_PICTURE_COLUMN_WIDTHS['stepped'], (156, 188)),
    ):
        for where, mode, height in product(('leading', 'between', 'closing'), ('box', 'join-after'), heights):
            name = f'{seed}-border-{mode}-{layout}-column-break-{where}-page-{height}'
            yield (name, seed, mode, height), widths, where


def consecutive_picture_column_break_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    layouts = (('equal', (5520, 5520, 5520)), ('wide-end', (4440, 4560, 7440)))
    for (layout, widths), mode, height in product(layouts, ('box', 'join-before'), (156, 205)):
        name = f'word-windows-picture-{mode}-{layout}-double-lead-page-{height}'
        yield (name, seed, mode, height), widths


def picture_column_break_across_page_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for count, mode in product((3, 4), ('box', 'join-before')):
        name = f'word-windows-picture-{mode}-{count}-leading-column-breaks'
        yield (name, seed, mode, 188), AUTHORED_PICTURE_COLUMN_WIDTHS['stepped'], count


def consecutive_leading_picture_column_border_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, count in product(('bottom', 'join-after'), (2, 3, 4)):
        name = f'word-windows-picture-{mode}-leading-{count}-columns-page-188'
        yield (name, seed, mode, 188), 'leading', count


def consecutive_inline_picture_column_border_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, where, count, height in product(
        ('box', 'join-after'), ('between', 'closing'), (2, 3), (168, 205),
    ):
        name = f'word-windows-picture-{mode}-{where}-{count}-columns-page-{height}'
        yield (name, seed, mode, height), where, count


def consecutive_wide_picture_column_border_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, where, count, height in product(
        ('bottom', 'join-before'), ('between', 'closing'), (2, 3), (168, 205),
    ):
        name = f'word-windows-picture-{mode}-wide-{where}-{count}-page-{height}'
        yield (name, seed, mode, height), where, count


def consecutive_equal_picture_column_border_variants(break_count):
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    modes, height, label = (
        (('box', 'join-after'), 188, 'double') if break_count == 2 else (('box',), 205, 'triple')
    )
    for mode, where, (column_count, layout) in product(
        modes, ('between', 'closing'), ((2, 'wide-columns'), (3, 'three-columns')),
    ):
        name = f'word-windows-picture-{mode}-equal-{column_count}-{where}-{label}'
        yield (name, seed, mode, height), where, layout


def mixed_picture_break_variants(*, controls):
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for layout, spots, modes, widths, heights in (
        ('lead', ('leading',), ('box', 'join-before', 'bottom'), (4440, 4560, 7440), (188,)),
        ('body', ('between', 'closing'), ('box', 'join-after'), (4440, 4560, 7440), (168, 205)),
        ('wide', ('between', 'closing'), ('bottom', 'join-before'), (7440, 4440, 4560), (188,)),
    ):
        for where, mode, height, kinds in product(
            spots, modes, heights, (('column', 'page'), ('page', 'column')),
        ):
            existing_match = (
                layout == 'lead' and mode == 'bottom'
                or layout == 'body' and kinds[0] == 'page' and height == 205
                or layout == 'wide' and (mode == 'bottom' or kinds[0] == 'page')
            )
            if controls == existing_match:
                order = '-'.join(kinds)
                name = f'word-windows-picture-{layout}-{mode}-{where}-{order}-{height}'
                yield (name, seed, mode, height), widths, where, kinds


def alternating_picture_break_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for where, modes in (('leading', ('box', 'join-before')), ('between', ('box', 'join-after'))):
        for mode, kinds in product(modes, (('column', 'page', 'column'), ('page', 'column', 'page'))):
            order = '-'.join(kinds)
            name = f'word-windows-picture-{mode}-{where}-{order}'
            yield (name, seed, mode, 188), where, kinds


def equal_column_mixed_picture_break_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for (count, layout), where, mode, height, kinds in product(
        ((2, 'wide-columns'), (3, 'three-columns')),
        ('leading', 'between', 'closing'), ('box', 'join-before', 'join-after'),
        (168, 205), (('column', 'page'), ('page', 'column')),
    ):
        order = '-'.join(kinds)
        name = f'word-windows-picture-equal-{count}-{mode}-{where}-{order}-{height}'
        yield (name, seed, mode, height), layout, where, kinds


def equal_column_alternating_picture_break_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for (count, layout), where, mode, kinds in product(
        ((2, 'wide-columns'), (3, 'three-columns')),
        ('leading', 'between', 'closing'), ('bottom', 'box'),
        (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        order = '-'.join(kinds)
        name = f'word-windows-picture-equal-{count}-{mode}-{where}-{order}-188'
        yield (name, seed, mode, 188), layout, where, kinds


def separated_picture_break_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    layouts = (
        ('equal', 'three-columns', None),
        ('stepped', None, LAST_WIDE_PICTURE_COLUMN_WIDTHS),
    )
    for (label, layout, widths), (positions, height), mode, kinds in product(
        layouts, ((('leading', 'between'), 188), (('between', 'closing'), 168)),
        ('box', 'join-before', 'join-after'), (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', label, mode, *positions, *kinds, str(height)))
        yield (name, seed, mode, height), layout, widths, tuple(zip(positions, kinds))


def mixed_picture_widow_off_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for mode, where, height, kinds in product(
        ('box', 'join-after'), ('leading', 'between', 'closing'), (168, 205),
        (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture-stepped-widow-off', mode, where, *kinds, str(height)))
        yield (name, seed, mode, height), where, kinds


def mixed_picture_keep_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', 'box'), ('keep-next-before', 'join-before'),
                ('keep-next-after', 'join-after'))
    for (setting, mode), where, height, kinds in product(
        profiles, ('leading', 'between', 'closing'), (168, 205),
        (('column', 'page'), ('page', 'column')),
    ):
        seed = f'{base}-{setting}-page-153'
        name = '-'.join(('word-windows-picture-stepped', setting, mode, where, *kinds, str(height)))
        yield (name, seed, mode, height), where, kinds, False


def equal_column_mixed_picture_pagination_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('widow-off', 'join-after'), ('keep-lines', 'box'), ('keep-next-after', 'join-after'))
    for (setting, mode), where, kinds in product(
        profiles, ('between', 'closing'), (('column', 'page'), ('page', 'column')),
    ):
        widow_off = setting == 'widow-off'
        seed = base if widow_off else f'{base}-{setting}-page-153'
        name = '-'.join(('word-windows-picture-equal', setting, mode, where, *kinds, '188'))
        yield (name, seed, mode, 188), where, kinds, widow_off


def mixed_picture_keep_boundary_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('keep-lines', 'box', 'between'), ('keep-lines', 'box', 'closing'),
        ('keep-next-after', 'join-after', 'leading'), ('keep-next-after', 'join-after', 'closing'),
    )
    for (setting, mode, where), height, kinds in product(
        profiles, (176, 192), (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture-stepped', setting, mode, where, *kinds, str(height)))
        yield (name, f'{base}-{setting}-page-153', mode, height), where, kinds


def mixed_picture_leading_join_variants():
    seed = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for height, kinds in product((168, 176), (('column', 'page'), ('page', 'column'))):
        name = '-'.join(('word-windows-picture-stepped-join-after-leading', *kinds, str(height)))
        yield (name, seed, 'join-after', height), 'leading', kinds


def mixed_picture_keep_text_prefix_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    for (setting, mode), height, kinds in product(
        (('keep-lines', 'box'), ('keep-next-after', 'join-after')),
        (168, 205), (('column', 'page'), ('page', 'column')),
    ):
        where = 'before-first-picture'
        name = '-'.join(('word-windows-picture-stepped', setting, mode, where, *kinds, str(height)))
        yield (name, f'{base}-{setting}-page-153', mode, height), where, kinds


def picture_separated_widow_off_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('widow-off', base, 'box'), ('widow-off', base, 'join-after'))
    placements = (('leading', 'between'), ('between', 'closing'))
    layouts = (('equal', 168), ('stepped', 188))
    for (setting, seed, mode), positions, (layout, height), kinds in product(
        profiles, placements, layouts, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *positions, *kinds, str(height)))
        yield (name, seed, mode, height), layout, tuple(zip(positions, kinds)), setting == 'widow-off'


def picture_separated_kept_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('keep-next-before', f'{base}-keep-next-before-page-153', 'join-before'),
                ('keep-next-after', f'{base}-keep-next-after-page-153', 'join-after'))
    placements = (('leading', 'between'), ('between', 'closing'), ('before-first-picture', 'closing'))
    layouts = (('equal', 176), ('stepped', 176))
    for (setting, seed, mode), positions, (layout, height), kinds in product(
        profiles, placements, layouts, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *positions, *kinds, str(height)))
        yield (name, seed, mode, height), layout, tuple(zip(positions, kinds)), setting == 'widow-off'


def picture_separated_keep_boundary_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('keep-next-after', f'{base}-keep-next-after-page-153', 'join-after'))
    placements = (('leading', 'closing'), ('before-first-picture', 'between'))
    layouts = (('stepped', 164), ('stepped', 196))
    for (setting, seed, mode), positions, (layout, height), kinds in product(
        profiles, placements, layouts, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *positions, *kinds, str(height)))
        yield (name, seed, mode, height), layout, tuple(zip(positions, kinds)), setting == 'widow-off'


def separated_picture_keep_width_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('keep-lines', 'box', ('before-first-picture', 'between')),
        ('keep-next-after', 'join-after', ('leading', 'closing')),
        ('keep-lines', 'box', ('leading', 'closing')),
    )
    widths = (('equal', None), ('wide-start', (7440, 4440, 4560)))
    for (setting, mode, positions), (layout, columns), kinds in product(
        profiles, widths, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *positions, *kinds, '170'))
        yield (name, f'{base}-{setting}-page-153', mode, 170), columns, tuple(zip(positions, kinds))


def separated_alternating_picture_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('plain', base, 'box'), ('plain', base, 'join-before'), ('plain', base, 'join-after'))
    positions = (('leading', 'between', 'closing'), ('before-first-picture', 'between', 'closing'))
    layouts = (('equal', None, 176), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 188))
    for (setting, seed, mode), where, (layout, widths, height), kinds in product(
        profiles, positions, layouts, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, tuple(zip(where, kinds))


def kept_separated_alternating_picture_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('keep-next-after', f'{base}-keep-next-after-page-153', 'join-after'))
    positions = (('leading', 'before-first-picture', 'closing'), ('before-first-picture', 'between', 'closing'))
    layouts = (('equal', None, 176), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 188))
    for (setting, seed, mode), where, (layout, widths, height), kinds in product(
        profiles, positions, layouts, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, tuple(zip(where, kinds))


def separated_alternating_picture_boundary_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('keep-next-after', f'{base}-keep-next-after-page-153', 'join-after'))
    positions = (('leading', 'between', 'closing'), ('before-first-picture', 'between', 'closing'))
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 164), ('wide-start', (7440, 4440, 4560), 170))
    for (setting, seed, mode), where, (layout, widths, height), kinds in product(
        profiles, positions, layouts, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, *where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, tuple(zip(where, kinds))


def mixed_picture_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('plain', base, 'box'), ('plain', base, 'join-after'))
    positions = ('leading', 'between')
    layouts = (('equal', None, 188),)
    gaps = (0, 8)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def kept_mixed_picture_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('keep-lines', f'{base}-keep-lines-page-153', 'box'),
        ('keep-next', f'{base}-keep-next-after-page-153', 'join-after'),
    )
    positions = ('between', 'closing')
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 170),)
    gaps = (0, 8)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def mixed_picture_padding_boundary_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('plain', base, 'box'),
        ('keep-next', f'{base}-keep-next-after-page-153', 'join-after'),
    )
    positions = ('leading', 'closing')
    layouts = (('equal', None, 172), ('wide-start', (7440, 4440, 4560), 176))
    gaps = (12,)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def mixed_picture_maximum_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('plain', base, 'join-after'))
    layouts = (('equal', None, 188), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206))
    for (setting, seed, mode), where, (layout, widths, height), kinds in product(
        profiles, (('leading', 'closing'), ('between', 'closing')),
        layouts, (('column', 'page'), ('page', 'column')),
    ):
        name = '-'.join(('word-windows-picture', layout, setting, mode, 'gap31', *where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, tuple(zip(where, kinds))


def mixed_picture_padding_transition_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('equal-between', base, 'join-after', ('between', 'closing'), None, 188),
        ('kept-between', base + '-keep-lines-page-153', 'box', ('between', 'closing'),
         LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206),
        ('kept-leading', base + '-keep-lines-page-153', 'box', ('leading', 'closing'),
         LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206),
    )
    gaps = ((14, 'all'), (18, 'all'), (22, 'all'), (26, 'all'), (29, 'all'), (31, 'top'), (31, 'bottom'))
    for (profile, seed, mode, where, widths, height), (gap, edges) in product(profiles, gaps):
        name = f'word-windows-gap-probe-{profile}-{gap}-{edges}'
        padding = gap if edges == 'all' else {edges: gap}
        breaks = tuple(zip(where, ('column', 'page')))
        yield (name, seed, mode, height), widths, breaks, padding


def alternating_picture_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('plain', base, 'box'), ('plain', base, 'join-after'))
    positions = (('leading',), ('between',))
    layouts = (('equal', None, 188), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206))
    gaps = (8, 18)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        position = '-'.join('pre-pic' if place == 'before-first-picture' else place for place in where)
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', position, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def separated_alternating_picture_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('plain', base, 'box'), ('plain', base, 'join-after'))
    positions = (('leading', 'between', 'closing'), ('before-first-picture', 'between', 'closing'))
    layouts = (('equal', None, 188), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206))
    gaps = (24,)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        position = '-'.join('pre-pic' if place == 'before-first-picture' else place for place in where)
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', position, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def kept_alternating_picture_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (
        ('keep-lines', f'{base}-keep-lines-page-153', 'box'),
        ('keep-next', f'{base}-keep-next-after-page-153', 'join-after'),
    )
    positions = (('leading', 'between', 'closing'), ('before-first-picture', 'between', 'closing'))
    layouts = (('equal', None, 188), ('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 206))
    gaps = (31,)
    for (setting, seed, mode), where, (layout, widths, height), space, kinds in product(
        profiles, positions, layouts, gaps, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        position = '-'.join('pre-pic' if place == 'before-first-picture' else place for place in where)
        name = '-'.join(('word-windows-picture', layout, setting, mode, f'gap{space}', position, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def picture_opening_padding_variants():
    base = 'word-windows-inline-pair-auto-480-align-baseline-28'
    profiles = (('keep-lines', f'{base}-keep-lines-page-153', 'box'),
                ('keep-next', f'{base}-keep-next-after-page-153', 'join-after'))
    gaps = ((28, 'all'), (30, 'all'), (31, 'top'), (31, 'bottom'))
    for (setting, seed, mode), (gap, edges), kinds in product(
        profiles, gaps, (('column', 'page', 'column'), ('page', 'column', 'page')),
    ):
        name = '-'.join(('word-windows-picture-open', setting, mode, f'gap{gap}', edges, *kinds, '188'))
        spacing = gap if edges == 'all' else {edges: gap}
        breaks = tuple(zip(('before-first-picture', 'between', 'closing'), kinds))
        yield (name, seed, mode, 188), breaks, spacing


def mixed_picture_alignment_variants():
    profiles = ((180, 'bottom', 28), (276, 'baseline', 28), (360, 'center', 28), (480, 'top', 28))
    positions = (('leading',), ('between',), ('closing',))
    modes = ('box',)
    layouts = (('equal', None, 176),)
    orders = (('column','page'), ('page','column'))
    space = 2
    for (pitch, alignment, size), where, mode, (layout, widths, height), kinds in product(
        profiles, positions, modes, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-{size}'
        places = '-'.join('pre-pic' if position == 'before-first-picture' else position for position in where)
        name = '-'.join(('word-windows-pic', f'{pitch}-{alignment}-{size}', layout, mode, f'gap{space}', places, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def separated_mixed_picture_alignment_variants():
    profiles = ((180, 'bottom', 28), (360, 'center', 28), (480, 'top', 28))
    positions = (('leading','closing'), ('between','closing'))
    modes = ('box', 'join-after')
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 188),)
    orders = (('column','page'), ('page','column'))
    space = 8
    for (pitch, alignment, size), where, mode, (layout, widths, height), kinds in product(
        profiles, positions, modes, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-{size}'
        places = '-'.join('pre-pic' if position == 'before-first-picture' else position for position in where)
        name = '-'.join(('word-windows-pic', f'{pitch}-{alignment}-{size}', layout, mode, f'gap{space}', places, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def small_mixed_picture_alignment_variants():
    profiles = ((360, 'center', 8), (480, 'baseline', 8))
    positions = (('leading','between','closing'), ('before-first-picture','between','closing'))
    modes = ('box', 'join-after')
    layouts = (('wide-start', (7440,4440,4560), 176),)
    orders = (('column','page','column'), ('page','column','page'))
    space = 18
    for (pitch, alignment, size), where, mode, (layout, widths, height), kinds in product(
        profiles, positions, modes, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-{size}'
        places = '-'.join('pre-pic' if position == 'before-first-picture' else position for position in where)
        name = '-'.join(('word-windows-pic', f'{pitch}-{alignment}-{size}', layout, mode, f'gap{space}', places, *kinds, str(height)))
        yield (name, seed, mode, height), widths, where, kinds, space


def mixed_picture_alignment_boundary_variants():
    profiles = (
        (276, 'top', 'box', 'equal', None, 188),
        (360, 'bottom', 'join-after', 'stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS, 196),
    )
    for (pitch, alignment, mode, layout, widths, height), positions, spacing, kinds in product(
        profiles, (('leading', 'closing'), ('before-first-picture', 'between')),
        (24, 31), (('column', 'page'), ('page', 'column')),
    ):
        seed = f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-28'
        where = '-'.join('pre-pic' if position == 'before-first-picture' else position for position in positions)
        name = '-'.join(('word-windows-pic', f'{pitch}-{alignment}-28', layout, mode,
                         f'gap{spacing}', where, *kinds, str(height)))
        yield (name, seed, mode, height), widths, tuple(zip(positions, kinds)), spacing


def opening_text_alignment_boundary_variants():
    for alignment, spacing, kinds in product(
        ('bottom', 'center'), (27, 29, 30), (('column', 'page'), ('page', 'column')),
    ):
        seed = f'word-windows-inline-pair-auto-360-align-{alignment}-28'
        name = '-'.join(('word-windows-pic-fit', '360', alignment, f'gap{spacing}', *kinds, '196'))
        yield (name, seed, 'join-after', 196), tuple(zip(('before-first-picture', 'between'), kinds)), spacing


def small_exact_mixed_picture_break_variants():
    rule = 'exact'
    profiles = ((16,'center',8,'box'),(24,'top',8,'join-after'))
    placements = (('leading','between','closing'),('before-first-picture','between','closing'))
    layouts = (('equal',None,170),('wide-start',(7440,4440,4560),188))
    space = 12
    orders = (('column','page','column'), ('page','column','page'))
    for (pitch,align,size,mode), where, (layout,widths,height), kinds in product(
        profiles, placements, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        places = '-'.join('pre-pic' if mark == 'before-first-picture' else mark for mark in where)
        label = 'min' if rule == 'atLeast' else rule
        name = '-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,places,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def exact_mixed_picture_break_variants():
    rule = 'exact'
    profiles = ((32,'top',28,'box'),(36,'bottom',28,'join-after'))
    placements = (('leading',),('between',))
    layouts = (('equal',None,190),('stepped',LAST_WIDE_PICTURE_COLUMN_WIDTHS,206))
    space = 6
    orders = (('column','page'), ('page','column'))
    for (pitch,align,size,mode), where, (layout,widths,height), kinds in product(
        profiles, placements, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        places = '-'.join('pre-pic' if mark == 'before-first-picture' else mark for mark in where)
        label = 'min' if rule == 'atLeast' else rule
        name = '-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,places,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def minimum_mixed_picture_break_variants():
    rule = 'atLeast'
    profiles = ((18,'baseline',28,'box'),(32,'center',28,'join-after'))
    placements = (('leading','closing'),('between','closing'))
    layouts = (('equal',None,184),('stepped',LAST_WIDE_PICTURE_COLUMN_WIDTHS,206))
    space = 8
    orders = (('column','page'), ('page','column'))
    for (pitch,align,size,mode), where, (layout,widths,height), kinds in product(
        profiles, placements, layouts, orders,
    ):
        seed = f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        places = '-'.join('pre-pic' if mark == 'before-first-picture' else mark for mark in where)
        label = 'min' if rule == 'atLeast' else rule
        name = '-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,places,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def fixed_picture_break_boundary_variants():
    profiles = (
        ('exact',32,'top','box',(184,194,202)),
        ('atLeast',32,'center','join-after',(178,190,198)),
    )
    for (rule,pitch,align,mode,heights), kinds in product(profiles,(('column','page'),('page','column'))):
        for height in heights:
            seed=f'word-windows-inline-pair-auto-480-align-{align}-28'
            label='min' if rule=='atLeast' else rule
            name='-'.join(('word-windows-pic-fit',label,str(pitch),align,mode,*kinds,str(height)))
            yield (name,seed,mode,height), None, ('between',), kinds, 6, (pitch*20,rule)


def unequal_short_fixed_picture_break_variants():
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS), ('wide-start', (7440,4440,4560)))
    profiles = (('exact',24,'top','join-after',8,12),('atLeast',20,'center','box',8,12))
    heights = (168,176)
    placements = (('leading','between','closing'),)
    orders = (('column','page','column'), ('page','column','page'))
    for (rule,pitch,align,mode,size,space), (layout,widths), height, where, kinds in product(
        profiles,layouts,heights,placements,orders,
    ):
        seed=f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        positions='-'.join('pre-pic' if place=='before-first-picture' else place for place in where)
        label='min' if rule=='atLeast' else rule
        name='-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,positions,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def unequal_exact_picture_break_variants():
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS), ('wide-start', (7440,4440,4560)))
    profiles = (('exact',32,'top','box',28,6),)
    heights = (170,178,188)
    placements = (('between',),('leading','closing'))
    orders = (('column','page'), ('page','column'))
    for (rule,pitch,align,mode,size,space), (layout,widths), height, where, kinds in product(
        profiles,layouts,heights,placements,orders,
    ):
        seed=f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        positions='-'.join('pre-pic' if place=='before-first-picture' else place for place in where)
        label='min' if rule=='atLeast' else rule
        name='-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,positions,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def unequal_minimum_picture_break_variants():
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS), ('wide-start', (7440,4440,4560)))
    profiles = (('atLeast',32,'center','join-after',28,6),)
    heights = (170,178,188)
    placements = (('between',),('before-first-picture','between'))
    orders = (('column','page'), ('page','column'))
    for (rule,pitch,align,mode,size,space), (layout,widths), height, where, kinds in product(
        profiles,layouts,heights,placements,orders,
    ):
        seed=f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        positions='-'.join('pre-pic' if place=='before-first-picture' else place for place in where)
        label='min' if rule=='atLeast' else rule
        name='-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,positions,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def unequal_fixed_picture_boundary_variants():
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS), ('wide-start', (7440,4440,4560)))
    profiles = (('exact',32,'top','box',28,6), ('atLeast',32,'center','join-after',28,6))
    layouts = (('stepped', LAST_WIDE_PICTURE_COLUMN_WIDTHS), ('wide-middle', (4440,7440,4560)))
    heights = (180,184)
    placements = (('between',),)
    orders = (('column','page'), ('page','column'))
    for (rule,pitch,align,mode,size,space), (layout,widths), height, where, kinds in product(
        profiles,layouts,heights,placements,orders,
    ):
        seed=f'word-windows-inline-pair-auto-480-align-{align}-{size}'
        positions='-'.join('pre-pic' if place=='before-first-picture' else place for place in where)
        label='min' if rule=='atLeast' else rule
        name='-'.join(('word-windows-pic',label,str(pitch),align,str(size),mode,layout,positions,*kinds,str(height)))
        yield (name,seed,mode,height), widths, where, kinds, space, (pitch*20,rule)


def unequal_fixed_picture_column_break_variants(keep_lines):
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    orders = (('column', 'page'), ('page', 'column'), ('column',)) if keep_lines else (('column',),)
    keep = 'keep-lines' if keep_lines else 'ordinary'
    for (rule, alignment, mode), height, kinds in product(profiles, (178, 188), orders):
        label = 'exact' if rule == 'exact' else 'min'
        name = '-'.join((
            'word-windows-pic', label, '32', alignment, '28', mode, 'stepped', keep,
            *kinds, str(height),
        ))
        seed = f'word-windows-inline-pair-auto-480-align-{alignment}-28'
        yield (name, seed, mode, height), (640, rule), kinds


def fixed_picture_kept_layout_variants(uniform_columns):
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (
        (('uniform', (4560, 4560, 4560)),) if uniform_columns else
        (('wide-middle', (4440, 7440, 4560)), ('equal', (4560, 4560, 4560)))
    )
    for (rule, alignment, mode), height, kinds, (layout, widths) in product(
        profiles, (178, 188), (('page', 'column'), ('column',)), layouts,
    ):
        label = 'exact' if rule == 'exact' else 'min'
        name = '-'.join((
            'word-windows-pic', label, '32', alignment, '28', mode, layout, 'keep-lines',
            *kinds, str(height),
        ))
        seed = f'word-windows-inline-pair-auto-480-align-{alignment}-28'
        yield (name, seed, mode, height), (640, rule), kinds, widths


def fixed_picture_wide_first_column_break_variants():
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-equal', (7440, 7440, 7440)))
    for (rule, alignment, mode), height, (layout, widths) in product(profiles, (145, 160), layouts):
        label = 'exact' if rule == 'exact' else 'min'
        name = '-'.join((
            'word-windows-pic', label, '32', alignment, '28', mode, layout,
            'ordinary', 'column', str(height),
        ))
        seed = f'word-windows-inline-pair-auto-480-align-{alignment}-28'
        yield (name, seed, mode, height), (640, rule), widths


def after_leading_fixed_picture_break_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-start',(7440,4440,4560)))
    for (rule,align,mode), (layout,widths), height, kinds in product(
        profiles, layouts, (162,178), (('column','page'),('page','column')),
    ):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,'32',align,'28',mode,layout,'leading-between',*kinds,str(height)))
        yield (name,seed,mode,height), widths, (640,rule), tuple(zip(('leading','between'),kinds)), None, False


def no_widow_fixed_picture_break_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-middle',(4440,7440,4560)))
    for (rule,align,mode), (layout,widths), height, kinds in product(
        profiles, layouts, (178,188), (('column',),('page','column')),
    ):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,'32',align,'28',mode,layout,'widow-off',*kinds,str(height)))
        yield (name,seed,mode,height), widths, (640,rule), (), kinds, True


def repeated_fixed_picture_column_break_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-equal',(7440,7440,7440)))
    for (rule,align,mode), (layout,widths), height, placement in product(
        profiles, layouts, (160,178), ('adjacent','separated'),
    ):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,'32',align,'28',mode,layout,placement,'repeat-column',str(height)))
        separated = (('leading','column'),('between','column'),('closing','column')) if placement=='separated' else ()
        yield (name,seed,mode,height), widths, (640,rule), separated, None if separated else ('column',)*3, False


def keep_next_fixed_picture_break_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-start',(7440,4440,4560)))
    for (rule,align,mode), (layout,widths), height, kinds in product(
        profiles, layouts, (160,178), (('column',),('column','page')),
    ):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,'32',align,'28',mode,layout,'keep-next',*kinds,str(height)))
        yield (name,seed,mode,height), widths, (640,rule), kinds


def keep_next_fixed_picture_break_position_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-start',(7440,4440,4560)))
    for (rule,align,mode), (layout,widths), height, position in product(
        profiles, layouts, (166,184), ('before-first-picture','closing'),
    ):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,'32',align,'28',mode,layout,'keep-next-edge',('pre-pic' if position=='before-first-picture' else position),'column',str(height)))
        yield (name,seed,mode,height), widths, (640,rule), position


def fixed_bordered_text_column_break_variants():
    for (name, seed, mode, height), widths, spacing, kinds in keep_next_fixed_picture_break_variants():
        if kinds == ('column',):
            yield (name.replace('word-windows-pic', 'word-windows-text'), seed, mode, height), widths, spacing


def fixed_picture_combined_keep_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-start',(7440,4440,4560)))
    orders = (('column','page'),('page','column'))
    for (rule,align,mode),(layout,widths),kinds in product(profiles, layouts, orders):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,align,mode,layout,'both-keeps',*kinds,'188'))
        yield (name,seed,mode,188), widths, (640,rule), kinds, True, None


def fixed_picture_tall_successor_variants():
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('stepped',(4440,4560,7440)), ('wide-start',(7440,4440,4560)))
    for (rule,align,mode),(layout,widths),height in product(profiles, layouts, (160,178,194)):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,align,mode,layout,'keep-next-tall','column',str(height)))
        yield (name,seed,mode,height), widths, (640,rule), ('column',), False, 840


def fixed_picture_before_successor_variants():
    profiles = (('exact','top','join-before'), ('atLeast','center','join-after'))
    layouts = (('equal',(4560,4560,4560)), ('wide-middle',(4440,7440,4560)))
    for (rule,align,mode),(layout,widths),height in product(profiles, layouts, (178,194,212)):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,align,mode,layout,'pre-pic-tall-next',str(height)))
        yield (name,seed,mode,height), widths, (640,rule)


def fixed_picture_tab_before_break_variants(explicit_tab):
    profiles = (('exact','top','box'), ('atLeast','center','join-after'))
    layouts = (('wide-start',(7440,4440,4560)), ('wide-middle',(4440,7440,4560)))
    for (rule,align,mode),(layout,widths),height in product(profiles, layouts, (160,178)):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = '-'.join(('word-windows-pic',label,align,mode,layout,('tab-stop-keep-next' if explicit_tab else 'tab-keep-next'),str(height)))
        yield (name,seed,mode,height), widths, (640,rule)


def fixed_picture_varied_tab_variants(stops, name_prefix=''):
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    for (rule, align, mode), (layout, widths), (tab, stop, height) in product(profiles, layouts, stops):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-{name_prefix}tab-{tab}-{stop}-{height}'
        yield (name, seed, mode, height), widths, (640, rule), tab, stop


def fixed_picture_left_tab_edge_variants():
    return fixed_picture_varied_tab_variants((('left', 3240, 162), ('left', 3840, 180)))


def fixed_picture_aligned_tab_variants():
    return fixed_picture_varied_tab_variants((
        ('center', 4320, 160), ('center', 4320, 178),
        ('right', 5160, 160), ('right', 5160, 178),
    ))


def fixed_picture_indented_tab_variants():
    return fixed_picture_varied_tab_variants(
        (('left', 3600, 162), ('left', 3600, 180)), name_prefix='indent-',
    )


def fixed_picture_roomy_aligned_tab_variants():
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('equal-wide', (7440, 7440, 7440)))
    stops = (('center', 4320, 198), ('right', 5160, 210))
    for (rule, align, mode), (layout, widths), (tab, stop, height) in product(profiles, layouts, stops):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-roomy-tab-{tab}-{height}'
        yield (name, seed, mode, height), widths, (640, rule), tab, stop


def fixed_picture_numeric_tab_variants(number):
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    kind = 'amount' if '.' in number else 'integer'
    for (rule, align, mode), (layout, widths), height in product(profiles, layouts, (160, 178)):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-tab-{kind}-{height}'
        yield (name, seed, mode, height), widths, (640, rule), number


def fixed_picture_long_aligned_tab_variants():
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    stops = (('center', 4320), ('right', 5160))
    for (rule, align, mode), (layout, widths), (tab, stop) in product(profiles, layouts, stops):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-tab-words-{tab}'
        yield (name, seed, mode, 178), widths, (640, rule), tab, stop


def fixed_picture_signed_tab_variants():
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    fields = (('negative', '-12.50'), ('grouped', '1,234.50'))
    for (rule, align, mode), (layout, widths), (kind, field) in product(profiles, layouts, fields):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-tab-{kind}-178'
        yield (name, seed, mode, 178), widths, (640, rule), 'decimal', 5400, field


def fixed_picture_spaced_tab_variants():
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    fields = (('center',4320, 'Two  words after this image'), ('right',5160,'Two  words after this image'))
    for (rule, align, mode), (layout, widths), (tab, stop, field) in product(profiles, layouts, fields):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-tab-{tab}-spaces'
        yield (name, seed, mode, 188), widths, (640, rule), tab, stop, field


def fixed_picture_positional_tab_variants(reference):
    profiles = (('exact', 'top', 'box'), ('atLeast', 'center', 'join-after'))
    layouts = (('wide-start', (7440, 4440, 4560)), ('wide-middle', (4440, 7440, 4560)))
    label_ref = '-indent' if reference == 'indent' else ''
    for (rule, align, mode), (layout, widths), tab in product(profiles, layouts, ('center', 'right')):
        label = 'exact' if rule == 'exact' else 'min'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        name = f'word-windows-pic-{label}-{align}-{mode}-{layout}-ptab{label_ref}-{tab}-178'
        yield (name, seed, mode, 178), widths, (640, rule), tab


PICTURE_POSITION_TAB_PROFILES = (
    ('exact', 'top', 'box', 'start', (7440, 4440, 4560)),
    ('atLeast', 'center', 'join-after', 'middle', (4440, 7440, 4560)),
)


def picture_position_tab_profiles(crossed=False):
    if not crossed:
        return PICTURE_POSITION_TAB_PROFILES
    exact, minimum = PICTURE_POSITION_TAB_PROFILES
    return (*exact[:-1], minimum[-1]), (*minimum[:-1], exact[-1])


def picture_position_tab_break_variants(kind):
    profiles = picture_position_tab_profiles(crossed=kind == 'line-edge-crossed')
    equal_width_edge = kind in ('line-edge', 'line-edge-indent', 'line-edge-unkept')
    if kind == 'roomy-line' or equal_width_edge:
        profiles = (
            ('exact', 'top', 'box', 'exact', (7440, 4440, 4560)),
            ('atLeast', 'center', 'join-after', 'minimum', (7440, 4440, 4560)),
        )
    if kind == 'line-edge-keep-lines-no-widow':
        profiles = profiles[:1]
    heights = {
        'line-edge-unequal': (179, 180), 'roomy-line': (245,),
        'line-edge-keep-lines': (179, 180), 'line-edge-keep-lines-unkept': (178, 179),
        'line-edge-keep-lines-no-widow': (178, 179),
        'line-edge-keep-lines-no-widow-kept': (178, 179),
        'line-edge-crossed': (179, 180),
        'line-edge-unequal-indent': (179, 180),
    }.get(kind, (178, 179) if equal_width_edge else (178,))
    references = {
        'line-edge': ('margin',), 'line-edge-indent': ('indent',),
        'line-edge-unequal': ('margin',), 'line-edge-unkept': ('margin',),
        'line-edge-keep-lines': ('margin',), 'line-edge-keep-lines-unkept': ('margin',),
        'line-edge-keep-lines-no-widow': ('margin',),
        'line-edge-keep-lines-no-widow-kept': ('margin',),
        'line-edge-crossed': ('margin',),
        'line-edge-unequal-indent': ('indent',),
    }.get(kind, ('margin', 'indent'))
    for (rule, align, mode, column, widths), reference, tab, height in product(
            profiles, references, ('center', 'right'), heights):
        if equal_width_edge or kind in (
            'line-edge-unequal', 'line-edge-unequal-indent', 'line-edge-crossed',
            'line-edge-keep-lines', 'line-edge-keep-lines-unkept',
            'line-edge-keep-lines-no-widow', 'line-edge-keep-lines-no-widow-kept',
        ):
            profile = 'exact' if rule == 'exact' else 'minimum'
            name = f'word-windows-pic-ptab-{kind}-{profile}-{tab}-{height}'
            if equal_width_edge:
                widths = (7440, 7440, 7440)
        else:
            name = f'word-windows-pic-ptab-{kind}-{column}-{reference}-{tab}'
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        yield (name, seed, mode, height), widths, (640, rule), reference, tab


def generate_picture_position_tab_breaks(output, kind):
    break_type, keep_next = {
        'column-spaces': ('column', True),
        'column-unkept': ('column', False),
        'line': ('textWrapping', True),
        'line-edge': ('textWrapping', True),
        'line-edge-indent': ('textWrapping', True),
        'line-edge-unkept': ('textWrapping', False),
        'line-edge-unequal': ('textWrapping', True),
        'line-edge-keep-lines': ('textWrapping', True),
        'line-edge-keep-lines-unkept': ('textWrapping', False),
        'line-edge-keep-lines-no-widow': ('textWrapping', False),
        'line-edge-keep-lines-no-widow-kept': ('textWrapping', True),
        'line-edge-crossed': ('textWrapping', True),
        'line-edge-unequal-indent': ('textWrapping', True),
        'line-unkept': ('textWrapping', False),
        'line-single': ('textWrapping', True),
        'roomy-line': ('textWrapping', True),
        'page': ('page', True),
        'page-unkept': ('page', False),
        'page-single': ('page', True),
    }[kind]
    for case, widths, spacing, reference, tab in picture_position_tab_break_variants(kind):
        yield from generate_bordered_pictures(
            output, cases=(case,), column_widths=widths, space=6, picture_line_spacing=spacing,
            column_break='between', column_break_kinds=(break_type,), keep_picture_next=keep_next,
            keep_picture_lines=kind in (
                'line-edge-keep-lines', 'line-edge-keep-lines-unkept',
                'line-edge-keep-lines-no-widow',
                'line-edge-keep-lines-no-widow-kept',
            ),
            disable_widow_control=kind in (
                'line-edge-keep-lines-no-widow', 'line-edge-keep-lines-no-widow-kept',
            ),
            opening_tab=True, opening_position_tab=tab, opening_position_tab_reference=reference,
            picture_side_indents=(240, 360) if reference == 'indent' else None,
            opening_tab_field_text='With pictures' if kind.endswith('-single') else 'With pictures ',
        )


def picture_position_tab_line_space_variants(kind='roomy-line-spaces'):
    narrow_columns = kind == 'line-edge-narrow-keep-lines'
    profiles = {
        'roomy-line-spaces': (
            ('exact', 'exact', 'top', 'box', 245, 4440),
            ('minimum', 'atLeast', 'center', 'join-after', 245, 4440),
        ),
        'line-edge-keep-lines-spaces': (
            ('178', 'exact', 'top', 'box', 178, 4440),
            ('179', 'exact', 'top', 'box', 179, 4440),
        ),
        'line-edge-narrow-keep-lines': tuple(
            (str(width // 20), 'exact', 'top', 'box', 179, width)
            for width in (2320, 2400, 2520, 2640)
        ),
    }[kind]
    tabs = ('center',) if narrow_columns else ('center', 'right')
    for (profile, rule, align, border, height, width), (label, trailing), tab in product(
            profiles, (('plain', ''), ('spaces', '   ')), tabs):
        name = f'word-windows-pic-ptab-{kind}-{profile}-{label}'
        if not narrow_columns:
            name += f'-{tab}'
        widths = (7440, width, 9000 - width)
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        yield (name, seed, border, height), widths, (640, rule), tab, 'With pictures' + trailing


def generate_picture_position_tab_line_spaces(output, kind='roomy-line-spaces'):
    short_page = kind != 'roomy-line-spaces'
    for case, widths, spacing, tab, text in picture_position_tab_line_space_variants(kind):
        yield from generate_bordered_pictures(
            output, cases=(case,), column_widths=widths, space=6,
            picture_line_spacing=spacing, column_break='between',
            column_break_kinds=('textWrapping',), keep_picture_next=True,
            keep_picture_lines=short_page, disable_widow_control=short_page,
            opening_tab=True, opening_position_tab=tab,
            opening_position_tab_reference='margin' if short_page else 'indent',
            picture_side_indents=None if short_page else (240, 360), opening_tab_field_text=text,
        )


def picture_position_tab_flow_control_variants(kind):
    if kind == 'kept-flow-right-spaces':
        blanks = (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0'))
        for flow, height, (label, text) in product(('column', 'page'), (178, 196), blanks):
            name = f'word-windows-pic-ptab-{kind}-exact-{flow}-{height}-{label}'
            seed = 'word-windows-inline-pair-auto-480-align-top-28'
            yield (
                (name, seed, 'box', height), (4440, 4560, 7440), (640, 'exact'),
                'right', 'margin', flow, 'With pictures' + text, True, True, None,
            )
        return
    mixed_height = {'kept-flow-wide-mixed': 178, 'kept-flow-room-mixed': 196}.get(kind)
    if mixed_height is not None:
        blanks = (('en-nbsp', '\u2002\u00a0\u2002'), ('nbsp-en', '\u00a0\u2002\u00a0'))
        for (rule, align, border, _, _), flow, (label, text) in product(
            PICTURE_POSITION_TAB_PROFILES, ('column', 'page'), blanks,
        ):
            profile = 'exact' if rule == 'exact' else 'minimum'
            name = f'word-windows-pic-ptab-{kind}-{profile}-{flow}-{mixed_height}-{label}'
            seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
            yield (
                (name, seed, border, mixed_height), (4440, 4560, 7440), (640, rule),
                'center', 'margin', flow, 'With pictures' + text, True, True, None,
            )
        return
    signed_indents = (('left-out', '\u2002\u2009\u2002'), ('right-out', '\u2002\u2003\u2002'))
    first_line_spaces = (('first', '\u2002\u2009\u2002'), ('hanging', '\u2002\u2003\u2002'))
    crossed_spaces = (('left-first', '\u2002\u2009\u2002'), ('right-hang', '\u2002\u2003\u2002'))
    hanging_depths = {
        'shallow': (240, -240, -120),
        'flush': (240, -240, -240),
        'deep': (240, -120, -540),
        'right-far': (240, -420, -360),
    }
    mixed_lines = (('right-first', '\u2002\u2003\u2002'), ('left-hang', '\u2002\u2009\u2002'))
    hanging_line_spaces = (
        ('shallow', '\u2002\u2003\u2002'), ('flush', '\u2002\u2003\u2002'),
        ('deep', '\u2002\u2009\u2002'), ('far', '\u2002\u2009\u2002'),
    )
    hanging_control_spaces = (('right', '\u2002\u2003\u2002'), ('left', '\u2002\u2009\u2002'))
    hanging_flow_widths = {
        'kept-flow-right-hang-tight-mid': (4440, 4320, 7440),
        'kept-flow-right-hang-wide-mid': (4440, 7440, 4560),
        'kept-flow-right-hang-tight-first': (4320, 4440, 7440),
    }
    hanging_flow_spaces = (('margin', '\u2002\u2003\u2002'), ('indent', '\u2002\u2009\u2002'))
    roomy_hanging_spaces = (
        ('shallow', '\u2002\u2003\u2002'), ('flush', '\u2002\u2003\u2002'),
        ('deep', '\u2002\u2009\u2002'), ('right-far', '\u2002\u2009\u2002'),
    )
    special_spaces = {
        'kept-room-right-signed': (
            ('left-margin', '\u2002\u2009\u2002'), ('right-margin', '\u2002\u2003\u2002'),
            ('left-indent', '\u2002\u2009\u2002'), ('right-indent', '\u2002\u2003\u2002'),
        ),
        'kept-room-right-hang-margin': roomy_hanging_spaces,
        'kept-room-right-hang-indent': roomy_hanging_spaces,
        'kept-flow-right-hang-wide-mid': hanging_flow_spaces,
        'kept-flow-right-hang-tight-mid': hanging_flow_spaces,
        'kept-flow-right-hang-tight-first': hanging_flow_spaces,
        'kept-flow-center-hang': hanging_control_spaces,
        'kept-flow-left-hang': hanging_control_spaces,
        'loose-line-right-hang': hanging_line_spaces,
        'loose-flow-right-hang': hanging_control_spaces,
        'kept-line-right-hang-margin': hanging_line_spaces,
        'kept-line-right-hang-indent': hanging_line_spaces,
        'kept-flow-right-margin-mixed-lines': mixed_lines,
        'kept-flow-right-indent-mixed-lines': mixed_lines,
        'kept-flow-right-margin-cross-indent': crossed_spaces,
        'kept-flow-right-indent-cross-indent': crossed_spaces,
        'kept-flow-right-margin-hang-depth': tuple((label, '\u2002\u2003\u2002') for label in hanging_depths),
        'kept-flow-right-margin-first-line': first_line_spaces,
        'kept-flow-right-indent-first-line': first_line_spaces,
        'kept-flow-right-margin-signed': signed_indents,
        'kept-flow-right-indent-signed': signed_indents,
        'kept-flow-wide-last-unicode-spaces': (('nbsp', '\u00a0' * 3), ('en', '\u2002' * 3)),
        'kept-flow-wide-last-typographic-spaces': (('em', '\u2003' * 3), ('thin', '\u2009' * 3)),
        'kept-flow-space-controls': (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0')),
        'kept-flow-center-indent': (('en-nbsp', '\u2002\u00a0\u2002'), ('nbsp-en', '\u00a0\u2002\u00a0')),
        'kept-flow-center-ascii-mix': (('en-space', ' \u2002 '), ('thin-nbsp', ' \u2009\u00a0')),
        'kept-flow-left-space-mix': (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0')),
        'kept-flow-right-ascii-mix': (('en-space', ' \u2002 '), ('thin-nbsp', ' \u2009\u00a0')),
        'kept-flow-right-indent': (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0')),
        'kept-flow-right-indent-blanks': (('plain', ''), ('ascii', '   ')),
        'kept-flow-right-uneven-indent': (('en-ascii', ' \u2002 '), ('nbsp', '\u00a0' * 3)),
        'kept-flow-center-uneven-indent': (('en-ascii', ' \u2002 '), ('nbsp', '\u00a0' * 3)),
        'kept-flow-left-uneven-indent': (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0')),
        'kept-flow-right-single-indent': (('left', '\u2002\u2003\u2002'), ('right', '\u2002\u2003\u2002')),
        'kept-flow-right-margin-indented': (('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0')),
        'kept-flow-right-margin-ascii': (('en-ascii', ' \u2002 '), ('nbsp', '\u00a0' * 3)),
        'kept-flow-right-margin-uneven': (('small', ' \u2002 '), ('reversed', '\u2002\u2009\u2002')),
        'kept-flow-right-thin-figure': (('en-thin', '\u2002\u2009\u2002'), ('figure', '\u2007' * 3)),
        'kept-line-right-indent': (
            ('plain', ''), ('ascii', '   '),
            ('wide', '\u2002\u2003\u2002'), ('narrow', '\u00a0\u2009\u00a0'),
        ),
    }.get(kind)
    if special_spaces is not None:
        reference = 'indent' if kind in (
            'kept-flow-center-indent', 'kept-flow-right-indent', 'kept-flow-right-indent-blanks',
            'kept-flow-right-uneven-indent', 'kept-flow-center-uneven-indent',
            'kept-flow-left-uneven-indent',
            'kept-flow-right-thin-figure', 'kept-flow-right-indent-signed',
            'kept-flow-right-indent-first-line', 'kept-flow-right-indent-cross-indent',
            'kept-flow-right-indent-mixed-lines',
            'kept-line-right-indent', 'kept-line-right-hang-indent', 'kept-room-right-hang-indent',
        ) else 'margin'
        tab = {
            'kept-flow-left-space-mix': 'left',
            'kept-flow-left-uneven-indent': 'left',
            'kept-flow-left-hang': 'left',
            'loose-line-right-hang': 'right',
            'loose-flow-right-hang': 'right',
            'kept-flow-right-hang-tight-mid': 'right',
            'kept-flow-right-hang-tight-first': 'right',
            'kept-flow-right-hang-wide-mid': 'right',
            'kept-room-right-hang-margin': 'right',
            'kept-room-right-hang-indent': 'right',
            'kept-room-right-signed': 'right',
            'kept-flow-right-ascii-mix': 'right',
            'kept-flow-right-indent': 'right',
            'kept-flow-right-indent-blanks': 'right',
            'kept-flow-right-uneven-indent': 'right',
            'kept-flow-right-single-indent': 'right',
            'kept-flow-right-margin-indented': 'right',
            'kept-flow-right-margin-ascii': 'right',
            'kept-flow-right-margin-uneven': 'right',
            'kept-flow-right-margin-signed': 'right',
            'kept-flow-right-indent-signed': 'right',
            'kept-flow-right-margin-first-line': 'right',
            'kept-flow-right-indent-first-line': 'right',
            'kept-flow-right-margin-cross-indent': 'right',
            'kept-flow-right-indent-cross-indent': 'right',
            'kept-flow-right-margin-hang-depth': 'right',
            'kept-flow-right-margin-mixed-lines': 'right',
            'kept-flow-right-indent-mixed-lines': 'right',
            'kept-flow-right-thin-figure': 'right',
            'kept-line-right-indent': 'right',
            'kept-line-right-hang-margin': 'right',
            'kept-line-right-hang-indent': 'right',
        }.get(kind, 'center')
        line_break = kind in (
            'kept-line-right-indent', 'kept-line-right-hang-margin',
            'kept-line-right-hang-indent', 'loose-line-right-hang',
        )
        keep_lines = kind not in ('loose-line-right-hang', 'loose-flow-right-hang')
        roomy = kind in ('kept-room-right-hang-margin', 'kept-room-right-hang-indent', 'kept-room-right-signed')
        breaks = (None,) if roomy else ('textWrapping',) if line_break else ('column', 'page')
        indented_margin = kind in ('kept-flow-right-margin-indented', 'kept-flow-right-margin-ascii')
        default_indents = (240, 360) if reference == 'indent' or indented_margin else None
        if kind in (
            'kept-flow-right-uneven-indent', 'kept-flow-center-uneven-indent', 'kept-flow-left-uneven-indent',
        ):
            default_indents = (360, 240)
        signed_sides = {'left-out': (-240, 360), 'right-out': (360, -240)}
        first_line_indents = {'first': (240, 360, 240), 'hanging': (240, 360, -360)}
        crossed_indents = {'left-first': (-240, 360, 240), 'right-hang': (240, -240, -360)}
        mixed_indents = {'right-first': (240, -240, 120), 'left-hang': (-240, 360, -240)}
        hanging_line_indents = {**hanging_depths, 'far': hanging_depths['right-far']}
        hanging_controls = {'right': crossed_indents['right-hang'], 'left': crossed_indents['left-first']}
        hanging_flow_indents = {'margin': (240, -240, -360), 'indent': (360, -120, -240)}
        indents_by_label = {
            'kept-flow-right-hang-tight-mid': hanging_flow_indents,
            'kept-flow-right-hang-tight-first': hanging_flow_indents,
            'kept-flow-right-hang-wide-mid': hanging_flow_indents,
            'kept-room-right-hang-margin': hanging_depths,
            'kept-room-right-hang-indent': hanging_depths,
            'kept-room-right-signed': {
                'left-margin': signed_sides['left-out'], 'left-indent': signed_sides['left-out'],
                'right-margin': (240, -240), 'right-indent': (240, -240),
            },
            'kept-flow-center-hang': hanging_controls,
            'kept-flow-left-hang': hanging_controls,
            'loose-line-right-hang': hanging_line_indents,
            'loose-flow-right-hang': hanging_controls,
            'kept-line-right-hang-margin': hanging_line_indents,
            'kept-line-right-hang-indent': hanging_line_indents,
            'kept-flow-right-margin-mixed-lines': mixed_indents,
            'kept-flow-right-indent-mixed-lines': mixed_indents,
            'kept-flow-right-margin-cross-indent': crossed_indents,
            'kept-flow-right-indent-cross-indent': crossed_indents,
            'kept-flow-right-margin-hang-depth': hanging_depths,
            'kept-flow-right-margin-first-line': first_line_indents,
            'kept-flow-right-indent-first-line': first_line_indents,
            'kept-flow-right-margin-signed': signed_sides,
            'kept-flow-right-indent-signed': signed_sides,
            'kept-flow-right-single-indent': {'left': (240, 0), 'right': (0, 360)},
            'kept-flow-right-margin-uneven': {'small': (120, 200), 'reversed': (360, 240)},
        }.get(kind, {})
        heights = (178,) if kind == 'kept-flow-right-margin-hang-depth' else (178, 196)
        widths = hanging_flow_widths.get(kind, (4440, 4560, 7440))
        if roomy:
            heights = (226, 252)
            widths = (7440, 4440, 4560)
        for flow, height, (label, blank) in product(breaks, heights, special_spaces):
            stop_reference = label if kind in hanging_flow_widths else reference
            if kind == 'kept-room-right-signed':
                stop_reference = label.rsplit('-', 1)[-1]
            flow_name = 'line' if flow == 'textWrapping' else flow or 'room'
            name = f'word-windows-pic-ptab-{kind}-{flow_name}-{height}-{label}'
            seed = 'word-windows-inline-pair-auto-480-align-top-28'
            yield (
                (name, seed, 'box', height), widths, (640, 'exact'),
                tab, stop_reference, flow, 'With pictures' + blank, keep_lines, True,
                indents_by_label.get(label, default_indents),
            )
        return
    profiles = picture_position_tab_profiles(crossed=kind == 'kept-flow-reversed')
    blank_length_height = {
        'kept-flow-wide-last-blank-length': 178,
        'kept-flow-wide-last-room-blank-length': 196,
    }.get(kind)
    for rule, align, border, _, widths in profiles:
        if blank_length_height is not None or kind in (
            'kept-flow-wide-last', 'kept-flow-wide-last-room', 'kept-flow-wide-last-indent',
        ):
            widths = (4440, 4560, 7440)
        profile, default_reference = ('exact', 'margin') if rule == 'exact' else ('minimum', 'indent')
        seed = f'word-windows-inline-pair-auto-480-align-{align}-28'
        if kind == 'kept-flow-equal':
            for flow, height in product(('column', 'page'), (178, 196)):
                name = f'word-windows-pic-ptab-{kind}-{profile}-{flow}-{height}'
                yield (
                    (name, seed, border, height), (4440, 4440, 4440), (640, rule),
                    'left', 'margin', flow, 'With pictures   ', True, True, None,
                )
            continue
        if kind in ('kept-flow-wide-last-room', 'kept-flow-wide-last-indent'):
            heights, reference = ((196, 205), 'margin') if kind.endswith('-room') else ((178, 196), 'indent')
            for flow, height in product(('column', 'page'), heights):
                name = f'word-windows-pic-ptab-{kind}-{profile}-{flow}-{height}'
                yield (
                    (name, seed, border, height), widths, (640, rule), 'center',
                    reference, flow, 'With pictures   ', True, True, (240, 360) if reference == 'indent' else None,
                )
            continue
        if blank_length_height is not None:
            for flow, spaces in product(('column', 'page'), (0, 7)):
                name = f'word-windows-pic-ptab-{kind}-{profile}-{flow}-{spaces}'
                yield (
                    (name, seed, border, blank_length_height), widths, (640, rule), 'center',
                    'margin', flow, 'With pictures' + ' ' * spaces, True, True, None,
                )
            continue
        if kind == 'left-breaks':
            variants = (
                (f'{label}-{reference}-left', '', 'left', reference, break_type, False, False)
                for (label, break_type), reference in product(
                    (('line', 'textWrapping'), ('column', 'column')), ('margin', 'indent'),
                )
            )
        elif kind in ('kept-flow-breaks', 'kept-flow-linked', 'kept-flow-reversed', 'kept-flow-wide-last'):
            variants = (
                (f'{flow}-{tab}', '   ', tab, 'margin', flow, True, True)
                for flow, tab in product(('column', 'page'), ('left', 'center'))
            )
        elif kind == 'left-flow-keep-widow':
            variants = (
                (f'{flow}-{label}', '   ', 'left', 'margin', flow, keep_lines, no_widow)
                for flow, (label, keep_lines, no_widow) in product(
                    ('column', 'page'), (('widow', True, False), ('unkept', False, True)),
                )
            )
        else:
            flow_break = {'column-trailing': 'column', 'page-trailing': 'page'}[kind]
            variants = (
                (f'{default_reference}-{label}-{tab}', trailing, tab, default_reference, flow_break, False, False)
                for (label, trailing), tab in product((('plain', ''), ('spaces', '   ')), ('center', 'right'))
            )
        for label, trailing, tab, reference, break_type, keep_lines, no_widow in variants:
            name = f'word-windows-pic-ptab-{kind}-{profile}-{label}'
            yield (
                (name, seed, border, 178), widths, (640, rule), tab, reference,
                break_type, 'With pictures' + trailing, keep_lines, no_widow, (240, 360) if reference == 'indent' else None,
            )


def generate_picture_position_tab_flow_controls(output, kind):
    keep_next = kind in (
        'column-trailing', 'page-trailing', 'left-breaks', 'kept-flow-linked',
        'kept-flow-wide-last', 'kept-flow-wide-last-room', 'kept-flow-wide-last-blank-length',
        'kept-flow-wide-last-room-blank-length', 'kept-flow-wide-last-indent',
        'kept-flow-wide-last-unicode-spaces', 'kept-flow-wide-last-typographic-spaces',
        'kept-flow-space-controls', 'kept-flow-center-indent', 'kept-flow-center-ascii-mix',
        'kept-flow-left-space-mix', 'kept-flow-right-ascii-mix',
        'kept-flow-right-indent', 'kept-flow-right-indent-blanks',
        'kept-flow-right-uneven-indent', 'kept-flow-center-uneven-indent',
        'kept-flow-left-uneven-indent', 'kept-flow-right-single-indent',
        'kept-flow-right-margin-indented', 'kept-flow-right-margin-ascii', 'kept-flow-right-thin-figure',
        'kept-flow-right-margin-uneven',
        'kept-flow-right-margin-signed', 'kept-flow-right-indent-signed',
        'kept-flow-right-margin-first-line', 'kept-flow-right-indent-first-line',
        'kept-flow-right-margin-cross-indent', 'kept-flow-right-indent-cross-indent',
        'kept-flow-right-margin-hang-depth',
        'kept-flow-right-margin-mixed-lines', 'kept-flow-right-indent-mixed-lines',
        'kept-line-right-indent', 'kept-line-right-hang-margin', 'kept-line-right-hang-indent',
        'kept-flow-right-spaces', 'kept-flow-wide-mixed', 'kept-flow-room-mixed',
        'kept-flow-center-hang', 'kept-flow-left-hang',
        'kept-flow-right-hang-tight-mid', 'kept-flow-right-hang-tight-first',
        'kept-flow-right-hang-wide-mid', 'kept-room-right-hang-margin', 'kept-room-right-hang-indent',
        'kept-room-right-signed',
    )
    for variant in picture_position_tab_flow_control_variants(kind):
        case, widths, spacing, tab, reference, break_type, text, keep_lines, no_widow, side_indents = variant
        yield from generate_bordered_pictures(
            output, cases=(case,), column_widths=widths, space=6, picture_line_spacing=spacing,
            uniform_columns=kind == 'kept-flow-equal',
            column_break='between' if break_type else None,
            column_break_kinds=(break_type,) if break_type else None,
            keep_picture_next=keep_next,
            keep_picture_lines=keep_lines, disable_widow_control=no_widow,
            opening_tab=True, opening_position_tab=tab, opening_position_tab_reference=reference,
            picture_side_indents=side_indents, opening_tab_field_text=text,
        )



def picture_position_tab_ending_variants(kind):
    left = ((-240, 360), '\u2002\u2009\u2002')
    right = ((240, -240), '\u2002\u2003\u2002')
    tab_sides = {
        'kept-room-right-tab-right-out': right,
        'kept-room-right-tab-left-out': left,
    }
    closing_spaces = {
        'kept-room-right-end-space': {'margin': '   ', 'indent': '\u2002\u2003\u2002'},
        'kept-room-right-end-nbsp': {'margin': '\u00a0\u2007\u00a0', 'indent': '\u2002\u2009\u2002'},
    }
    seed = 'word-windows-inline-pair-auto-480-align-top-28'
    mixed_endings = {
        'kept-tab-after-br': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-center': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-center-left': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-center': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-center-left': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-default': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-page-default': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-page-center': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-no-tab': ('\u2002\u2009\u2002', None),
        'kept-tab-after-br-empty': ('\u2002\u2009\u2002', None),
        'kept-tab-after-br-space': ('\u2002\u2009\u2002', None),
        'kept-tab-after-br-medium-math-ideo': ('\u205f\u3000', None),
        'kept-tab-after-br-punctuation-ideo': ('\u2008\u3000', None),
        'kept-tab-after-br-sixth-ideo': ('\u2006\u3000', None),
        'kept-tab-after-page-medium-math-ideo': ('\u205f\u3000', None),
        'kept-tab-after-page-punctuation-ideo': ('\u2008\u3000', None),
        'kept-tab-after-page-sixth-ideo': ('\u2006\u3000', None),
        'kept-tab-after-br-ideo-medium-math': ('\u3000\u205f', None),
        'kept-tab-after-br-ideo-punctuation': ('\u3000\u2008', None),
        'kept-tab-after-br-ideo-sixth': ('\u3000\u2006', None),
        'kept-tab-after-col-medium-math-ideo': ('\u205f\u3000', None),
        'kept-tab-after-col-medium-math-only': ('\u205f', None),
        'kept-tab-after-col-punctuation-ideo': ('\u2008\u3000', None),
        'kept-tab-after-col-punctuation-only': ('\u2008', None),
        'kept-tab-after-col-sixth-ideo': ('\u2006\u3000', None),
        'kept-tab-after-col-sixth-only': ('\u2006', None),
        'kept-tab-after-col-third-double': ('\u2004\u2004', None),
        'kept-tab-after-col-ideo-medium-math': ('\u3000\u205f', None),
        'kept-tab-after-col-ideo-punctuation': ('\u3000\u2008', None),
        'kept-tab-after-col-ideo-sixth': ('\u3000\u2006', None),
        'kept-tab-after-page-ideo-medium-math': ('\u3000\u205f', None),
        'kept-tab-after-page-ideo-punctuation': ('\u3000\u2008', None),
        'kept-tab-after-page-ideo-sixth': ('\u3000\u2006', None),
        'kept-tab-after-br-medium-math-only': ('\u205f', None),
        'kept-tab-after-br-punctuation-only': ('\u2008', None),
        'kept-tab-after-br-sixth-only': ('\u2006', None),
        'kept-tab-after-page-medium-math-only': ('\u205f', None),
        'kept-tab-after-page-punctuation-only': ('\u2008', None),
        'kept-tab-after-page-sixth-only': ('\u2006', None),
        'kept-tab-after-page-third-double': ('\u2004\u2004', None),
        'kept-tab-after-br-emquad': ('\u2001', None),
        'kept-tab-after-br-enquad': ('\u2000', None),
        'kept-tab-after-br-ideo-quarter': ('\u3000\u2005', None),
        'kept-tab-after-page-ideo-quarter': ('\u3000\u2005', None),
        'kept-tab-after-br-ideo-hair': ('\u3000\u200a', None),
        'kept-tab-after-br-ideo-third': ('\u3000\u2004', None),
        'kept-tab-after-br-quarter-ideo': ('\u2005\u3000', None),
        'kept-tab-after-br-quarter-only': ('\u2005', None),
        'kept-tab-after-br-third-double': ('\u2004\u2004', None),
        'kept-tab-after-col-ideo-quarter': ('\u3000\u2005', None),
        'kept-tab-after-page-ideo-hair': ('\u3000\u200a', None),
        'kept-tab-after-page-ideo-third': ('\u3000\u2004', None),
        'kept-tab-after-page-quarter-ideo': ('\u2005\u3000', None),
        'kept-tab-after-page-quarter-only': ('\u2005', None),
        'kept-tab-after-br-ideo-emquad': ('\u3000\u2001', None),
        'kept-tab-after-br-ideo-enquad': ('\u3000\u2000', None),
        'kept-tab-after-page-ideo-emquad': ('\u3000\u2001', None),
        'kept-tab-after-page-ideo-enquad': ('\u3000\u2000', None),
        'kept-tab-medium-math-para-end': ('\u205f', None),
        'kept-tab-ideo-medium-math-para-end': ('\u3000\u205f', None),
        'kept-tab-medium-math-ideo-para-end': ('\u205f\u3000', None),
        'kept-tab-punctuation-para-end': ('\u2008', None),
        'kept-tab-ideo-punctuation-para-end': ('\u3000\u2008', None),
        'kept-tab-punctuation-ideo-para-end': ('\u2008\u3000', None),
        'kept-tab-sixth-para-end': ('\u2006', None),
        'kept-tab-ideo-sixth-para-end': ('\u3000\u2006', None),
        'kept-tab-sixth-ideo-para-end': ('\u2006\u3000', None),
        'kept-tab-third-double-para-end': ('\u2004\u2004', None),
        'kept-tab-ideo-only-para-end': ('\u3000', None),
        'kept-tab-ideo-double-para-end': ('\u3000\u3000', None),
        'kept-tab-ideo-quarter-para-end': ('\u3000\u2005', None),
        'kept-tab-quarter-ideo-para-end': ('\u2005\u3000', None),
        'kept-tab-ideo-narrow-para-end': ('\u3000\u202f', None),
        'kept-tab-narrow-ideo-para-end': ('\u202f\u3000', None),
        'kept-tab-ideo-hair-para-end': ('\u3000\u200a', None),
        'kept-tab-hair-ideo-para-end': ('\u200a\u3000', None),
        'kept-tab-ideo-fig-para-end': ('\u3000\u2007', None),
        'kept-tab-fig-ideo-para-end': ('\u2007\u3000', None),
        'kept-tab-ideo-nbsp-para-end': ('\u3000\xa0', None),
        'kept-tab-nbsp-ideo-para-end': ('\xa0\u3000', None),
        'kept-tab-quarter-para-end': ('\u2005', None),
        'kept-tab-after-br-hair-ideo': ('\u200a\u3000', None),
        'kept-tab-after-page-hair-ideo': ('\u200a\u3000', None),
        'kept-tab-after-br-third-ideo': ('\u2004\u3000', None),
        'kept-tab-after-page-third-ideo': ('\u2004\u3000', None),
        'kept-tab-after-br-en-only': ('\u2002', None),
        'kept-tab-after-br-em-only': ('\u2003', None),
        'kept-tab-after-page-en-only': ('\u2002', None),
        'kept-tab-after-page-em-only': ('\u2003', None),
        'kept-tab-after-col-enquad': ('\u2000', None),
        'kept-tab-after-col-emquad': ('\u2001', None),
        'kept-tab-after-br-third-only': ('\u2004', None),
        'kept-tab-after-page-enquad': ('\u2000', None),
        'kept-tab-after-page-emquad': ('\u2001', None),
        'kept-tab-after-br-ideo-nbsp-narrow': ('\u3000\xa0\u202f', None),
        'kept-tab-after-page-ideo-nbsp-narrow': ('\u3000\xa0\u202f', None),
        'kept-tab-after-col-ideo-nbsp-narrow': ('\u3000\xa0\u202f', None),
        'kept-tab-after-page-fig-ideo': ('\u2003\u2007\u3000\u2003', None),
        'kept-tab-after-col-ideo-fig': ('\u2003\u3000\u2007\u2003', None),
        'kept-tab-after-br-narrow-nbsp-ideo': ('\u202f\xa0\u3000', None),
        'kept-tab-after-page-narrow-nbsp-ideo': ('\u202f\xa0\u3000', None),
        'kept-tab-after-col-narrow-nbsp-ideo': ('\u202f\xa0\u3000', None),
        'kept-tab-after-br-narrow-ideo-em': ('\u202f\u3000\u2003', None),
        'kept-tab-after-page-narrow-ideo-em': ('\u202f\u3000\u2003', None),
        'kept-tab-after-br-em-narrow-ideo': ('\u2003\u202f\u3000', None),
        'kept-tab-after-page-em-narrow-ideo': ('\u2003\u202f\u3000', None),
        'kept-tab-after-br-fig-ideo-pair': ('\u2007\u3000', None),
        'kept-tab-after-page-fig-ideo-pair': ('\u2007\u3000', None),
        'kept-tab-after-col-fig-ideo-pair': ('\u2007\u3000', None),
        'kept-tab-after-br-ideo-fig-pair': ('\u3000\u2007', None),
        'kept-tab-after-page-ideo-fig-pair': ('\u3000\u2007', None),
        'kept-tab-after-col-ideo-fig-pair': ('\u3000\u2007', None),
        'kept-tab-after-br-fig-ideo-em': ('\u2007\u3000\u2003', None),
        'kept-tab-after-page-fig-ideo-em': ('\u2007\u3000\u2003', None),
        'kept-tab-after-br-em-fig-ideo': ('\u2003\u2007\u3000', None),
        'kept-tab-after-page-em-fig-ideo': ('\u2003\u2007\u3000', None),
        'kept-tab-after-page-fig-only': ('\u2007', None),
        'kept-tab-after-col-fig-only': ('\u2007', None),
        'kept-tab-after-page-fig-em': ('\u2007\u2003', None),
        'kept-tab-after-col-fig-em': ('\u2007\u2003', None),
        'kept-tab-after-page-narrow-fig-pair': ('\u202f\u2007', None),
        'kept-tab-after-col-narrow-fig-pair': ('\u202f\u2007', None),
        'kept-tab-after-page-fig-narrow-pair': ('\u2007\u202f', None),
        'kept-tab-after-col-fig-narrow-pair': ('\u2007\u202f', None),
        'kept-tab-after-br-narrow-ideo-pair': ('\u202f\u3000', None),
        'kept-tab-after-page-narrow-ideo-pair': ('\u202f\u3000', None),
        'kept-tab-after-col-narrow-ideo-pair': ('\u202f\u3000', None),
        'kept-tab-after-page-ideo-fig': ('\u2003\u3000\u2007\u2003', None),
        'kept-tab-after-col-fig-ideo': ('\u2003\u2007\u3000\u2003', None),
        'kept-tab-after-page-ideo-narrow-pair': ('\u3000\u202f', None),
        'kept-tab-after-col-ideo-narrow-pair': ('\u3000\u202f', None),
        'kept-tab-after-page-narrow-ideo': ('\u2003\u202f\u3000\u2003', None),
        'kept-tab-after-col-ideo-narrow': ('\u2003\u3000\u202f\u2003', None),
        'kept-tab-after-page-ideo-narrow': ('\u2003\u3000\u202f\u2003', None),
        'kept-tab-after-col-narrow-ideo': ('\u2003\u202f\u3000\u2003', None),
        'kept-tab-after-page-narrow-only': ('\u202f', None),
        'kept-tab-after-col-narrow-only': ('\u202f', None),
        'kept-tab-after-br-narrow-ideo': ('\u2003\u202f\u3000\u2003', None),
        'kept-tab-after-br-ideo-narrow': ('\u2003\u3000\u202f\u2003', None),
        'kept-tab-after-br-ideo-narrow-pair': ('\u3000\u202f', None),
        'kept-tab-after-br-ideo-nbsp': ('\u2003\u3000\xa0\u2003', None),
        'kept-tab-after-page-ideo-nbsp': ('\u2003\u3000\xa0\u2003', None),
        'kept-tab-after-col-nbsp-ideo': ('\u2003\xa0\u3000\u2003', None),
        'kept-tab-after-br-narrow-only': ('\u202f', None),
        'kept-tab-after-br-fig-only': ('\u2007', None),
        'kept-tab-after-br-nbsp-ideo': ('\u2003\xa0\u3000\u2003', None),
        'kept-tab-after-br-wide-blanks': ('\u2003\u3000\u2003', None),
        'kept-tab-after-br-ideo-only': ('\u3000', None),
        'kept-tab-after-br-wide-fig': ('\u2003\u3000\u2007\u2003', None),
        'kept-tab-after-br-fig-wide': ('\u2003\u2007\u3000\u2003', None),
        'kept-tab-after-br-nbsp-thin': ('\u2002\xa0\u2009', None),
        'kept-tab-after-page-nbsp': ('\xa0\u2007\u202f', None),
        'kept-tab-after-col-wide-blanks': ('\u2003\u3000\u2003', None),
        'kept-tab-after-br-nbsp-empty': ('\xa0\u2007\u202f', None),
        'kept-tab-after-br-mixed': ('\xa0\u2007 ', None),
        'kept-tab-after-col-nbsp': ('\xa0\u2007\u202f', None),
        'kept-tab-after-page-fig': ('\u2002\u2007\u2002', None),
        'kept-tab-after-br-ascii': ('   ', None),
        'kept-tab-after-br-nbsp': ('\xa0\u2007\u202f', None),
        'kept-tab-after-col-fig': ('\u2002\u2007\u2002', None),
        'kept-tab-after-page-wide': ('\u2003\u3000\u2003', None),
        'kept-tab-after-col-empty': ('\u2002\u2009\u2002', None),
        'kept-tab-after-page-empty': ('\u2002\u2009\u2002', None),
        'kept-tab-after-page-no-tab': ('\u2002\u2009\u2002', None),
        'kept-tab-after-col-no-tab': ('\u2002\u2009\u2002', None),
        'kept-tab-after-br-wide-text': ('\u2002\u2009\u2002', None),
        'kept-tab-after-br-behind': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-default': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-behind': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-left-near': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-left-center': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-right': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-br-decimal': ('\u2002\u2009\u2002', '12.75 USD'),
        'kept-tab-after-col-left-near': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-left-center': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-right': ('\u2002\u2009\u2002', 'End'),
        'kept-tab-after-col-decimal': ('\u2002\u2009\u2002', '12.75 USD'),
        'kept-tab-two-left': (' ', 'End'),
        'kept-tab-two-center': (' ', 'End'),
        'kept-tab-center-before': (' ', 'End'),
        'kept-tab-right-edge': (' ', 'End'),
        'kept-tab-dec-out': (' ', '12.75 USD'),
        'kept-tab-cont-text': (' ', 'Longer words'),
        'kept-tab-pos-in': (' ', 'End'),
        'kept-tab-pos-edge': (' ', 'End'),
        'kept-tab-pos-far': (' ', 'End'),
        'kept-tab-pos-out': (' ', 'End'),
        'kept-tab-pos-near': (' ', 'End'),
        'kept-tab-nbsp': ('\u00a0\u2007\u00a0', 'End'),
        'kept-tab-shy-blanks': ('\u202f\u2007\u202f', 'End'),
        'kept-tab-fig-blanks': ('\u2007\u2007\u2007\u2007', 'End'),
        'kept-tab-med-blanks': ('\u00a0\u00a0\u00a0\u00a0\u00a0', 'End'),
        'kept-hair-end': ('\u200a', None),
        'kept-narrow-nbsp': ('\u202f\u2007\u202f', None),
        'kept-next-words': (' ', 'Two words'),
        'kept-tab-wide-end': ('\u2003\u2003\u2003', 'End'),
    }
    if kind == 'kept-tab-edge-heights':
        indents, spaces = right
        for height in (244, 248, 250, 251, 252, 253, 254, 256, 260):
            case = (f'word-windows-pic-ptab-{kind}-{height}', seed, 'box', height)
            yield case, 'margin', indents, spaces, ' ', 'End'
    elif kind in mixed_endings:
        closing_space, closing_tab_text = mixed_endings[kind]
        for height, reference, (side, (indents, spaces)) in product(
            (226, 252), ('margin', 'indent'), (('left', left), ('right', right)),
        ):
            case = (f'word-windows-pic-ptab-{kind}-room-{height}-{reference}-{side}', seed, 'box', height)
            yield case, reference, indents, spaces, closing_space, closing_tab_text
    elif kind in tab_sides:
        indents, spaces = tab_sides[kind]
        for height, reference, end in product((226, 252), ('margin', 'indent'), ('end', 'text')):
            case = (f'word-windows-pic-ptab-{kind}-room-{height}-{reference}-{end}', seed, 'box', height)
            yield case, reference, indents, spaces, ' ', 'End' if end == 'text' else ''
    else:
        for height, (side, (indents, spaces)), reference in product(
            (226, 252), (('left', left), ('right', right)), ('margin', 'indent'),
        ):
            case = (f'word-windows-pic-ptab-{kind}-room-{height}-{side}-{reference}', seed, 'box', height)
            yield case, reference, indents, spaces, closing_spaces[kind][reference], None


def generate_picture_position_tab_ending_controls(output, kind):
    tab_stops = {
        'kept-tab-after-br': (('left', 7440),),
        'kept-tab-after-col': (('left', 7440),),
        'kept-tab-pos-near': (('left', 1920),),
        'kept-tab-pos-in': (('left', 7200),),
        'kept-tab-pos-edge': (('left', 7440),),
        'kept-tab-edge-heights': (('left', 7440),),
        'kept-tab-pos-far': (('left', 7500),),
        'kept-tab-pos-out': (('left', 7800),),
        'kept-tab-center-before': (('center', 1920),),
        'kept-tab-right-edge': (('right', 7500),),
        'kept-tab-dec-out': (('decimal', 7800),),
        'kept-tab-cont-text': (('left', 7440),),
        'kept-tab-after-br-center': (('center', 3300),),
        'kept-tab-after-br-center-left': (('center', 3300), ('left', 7440)),
        'kept-tab-after-col-center': (('center', 3300),),
        'kept-tab-after-col-center-left': (('center', 3300), ('left', 7440)),
        'kept-tab-after-br-default': (),
        'kept-tab-after-page-center': (('center', 3300),),
        'kept-tab-after-br-behind': (('right', 20),),
        'kept-tab-after-col-default': (),
        'kept-tab-after-col-behind': (('right', 20),),
        'kept-tab-after-br-left-near': (('left', 3300),),
        'kept-tab-after-br-left-center': (('left', 3300), ('center', 7440)),
        'kept-tab-after-br-right': (('right', 3300),),
        'kept-tab-after-br-decimal': (('decimal', 3300),),
        'kept-tab-after-col-left-near': (('left', 3300),),
        'kept-tab-after-col-left-center': (('left', 3300), ('center', 7440)),
        'kept-tab-after-col-right': (('right', 3300),),
        'kept-tab-after-col-decimal': (('decimal', 3300),),
    }
    closing_tab_breaks = {
        'kept-tab-after-br': ('line', 'Marker'),
        'kept-tab-after-col': ('column', 'Marker'),
        'kept-tab-after-br-center': ('line', 'Marker'),
        'kept-tab-after-br-center-left': ('line', 'Marker'),
        'kept-tab-after-col-center': ('column', 'Marker'),
        'kept-tab-after-col-center-left': ('column', 'Marker'),
        'kept-tab-after-br-default': ('line', 'Marker'),
        'kept-tab-after-page-default': ('page', 'Marker'),
        'kept-tab-after-page-center': ('page', 'Marker'),
        'kept-tab-after-br-no-tab': ('line', 'MarkerEnd'),
        'kept-tab-after-br-empty': ('line', ''),
        'kept-tab-after-br-space': ('line', '    '),
        'kept-tab-after-br-medium-math-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-br-punctuation-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-br-sixth-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-medium-math-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-page-punctuation-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-page-sixth-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-br-ideo-medium-math': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-punctuation': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-sixth': ('line', 'MarkerEnd'),
        'kept-tab-after-col-medium-math-ideo': ('column', ''),
        'kept-tab-after-col-medium-math-only': ('column', ''),
        'kept-tab-after-col-punctuation-ideo': ('column', ''),
        'kept-tab-after-col-punctuation-only': ('column', ''),
        'kept-tab-after-col-sixth-ideo': ('column', ''),
        'kept-tab-after-col-sixth-only': ('column', ''),
        'kept-tab-after-col-third-double': ('column', ''),
        'kept-tab-after-col-ideo-medium-math': ('column', ''),
        'kept-tab-after-col-ideo-punctuation': ('column', ''),
        'kept-tab-after-col-ideo-sixth': ('column', ''),
        'kept-tab-after-page-ideo-medium-math': ('page', 'MarkerEnd'),
        'kept-tab-after-page-ideo-punctuation': ('page', 'MarkerEnd'),
        'kept-tab-after-page-ideo-sixth': ('page', 'MarkerEnd'),
        'kept-tab-after-br-medium-math-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-punctuation-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-sixth-only': ('line', 'MarkerEnd'),
        'kept-tab-after-page-medium-math-only': ('page', 'MarkerEnd'),
        'kept-tab-after-page-punctuation-only': ('page', 'MarkerEnd'),
        'kept-tab-after-page-sixth-only': ('page', 'MarkerEnd'),
        'kept-tab-after-page-third-double': ('page', 'MarkerEnd'),
        'kept-tab-after-br-emquad': ('line', 'MarkerEnd'),
        'kept-tab-after-br-enquad': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-quarter': ('line', 'MarkerEnd'),
        'kept-tab-after-page-ideo-quarter': ('page', 'MarkerEnd'),
        'kept-tab-after-br-ideo-hair': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-third': ('line', 'MarkerEnd'),
        'kept-tab-after-br-quarter-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-br-quarter-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-third-double': ('line', 'MarkerEnd'),
        'kept-tab-after-col-ideo-quarter': ('column', ''),
        'kept-tab-after-page-ideo-hair': ('page', 'MarkerEnd'),
        'kept-tab-after-page-ideo-third': ('page', 'MarkerEnd'),
        'kept-tab-after-page-quarter-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-page-quarter-only': ('page', 'MarkerEnd'),
        'kept-tab-after-br-ideo-emquad': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-enquad': ('line', 'MarkerEnd'),
        'kept-tab-after-page-ideo-emquad': ('page', 'MarkerEnd'),
        'kept-tab-after-page-ideo-enquad': ('page', 'MarkerEnd'),
        'kept-tab-after-br-hair-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-hair-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-br-third-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-third-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-br-en-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-em-only': ('line', 'MarkerEnd'),
        'kept-tab-after-page-en-only': ('page', 'MarkerEnd'),
        'kept-tab-after-page-em-only': ('page', 'MarkerEnd'),
        'kept-tab-after-col-enquad': ('column', ''),
        'kept-tab-after-col-emquad': ('column', ''),
        'kept-tab-after-br-third-only': ('line', 'MarkerEnd'),
        'kept-tab-after-page-enquad': ('page', 'MarkerEnd'),
        'kept-tab-after-page-emquad': ('page', 'MarkerEnd'),
        'kept-tab-after-br-ideo-nbsp-narrow': ('line', 'MarkerEnd'),
        'kept-tab-after-page-ideo-nbsp-narrow': ('page', 'MarkerEnd'),
        'kept-tab-after-col-ideo-nbsp-narrow': ('column', ''),
        'kept-tab-after-page-fig-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-col-ideo-fig': ('column', ''),
        'kept-tab-after-br-narrow-nbsp-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-narrow-nbsp-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-col-narrow-nbsp-ideo': ('column', ''),
        'kept-tab-after-br-narrow-ideo-em': ('line', 'MarkerEnd'),
        'kept-tab-after-page-narrow-ideo-em': ('page', 'MarkerEnd'),
        'kept-tab-after-br-em-narrow-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-em-narrow-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-br-fig-ideo-pair': ('line', 'MarkerEnd'),
        'kept-tab-after-page-fig-ideo-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-fig-ideo-pair': ('column', ''),
        'kept-tab-after-br-ideo-fig-pair': ('line', 'MarkerEnd'),
        'kept-tab-after-page-ideo-fig-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-ideo-fig-pair': ('column', ''),
        'kept-tab-after-br-fig-ideo-em': ('line', 'MarkerEnd'),
        'kept-tab-after-page-fig-ideo-em': ('page', 'MarkerEnd'),
        'kept-tab-after-br-em-fig-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-page-em-fig-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-page-fig-only': ('page', 'MarkerEnd'),
        'kept-tab-after-col-fig-only': ('column', ''),
        'kept-tab-after-page-fig-em': ('page', 'MarkerEnd'),
        'kept-tab-after-col-fig-em': ('column', ''),
        'kept-tab-after-page-narrow-fig-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-narrow-fig-pair': ('column', ''),
        'kept-tab-after-page-fig-narrow-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-fig-narrow-pair': ('column', ''),
        'kept-tab-after-br-narrow-ideo-pair': ('line', 'MarkerEnd'),
        'kept-tab-after-page-narrow-ideo-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-narrow-ideo-pair': ('column', ''),
        'kept-tab-after-page-ideo-fig': ('page', 'MarkerEnd'),
        'kept-tab-after-col-fig-ideo': ('column', ''),
        'kept-tab-after-page-ideo-narrow-pair': ('page', 'MarkerEnd'),
        'kept-tab-after-col-ideo-narrow-pair': ('column', ''),
        'kept-tab-after-page-narrow-ideo': ('page', 'MarkerEnd'),
        'kept-tab-after-col-ideo-narrow': ('column', ''),
        'kept-tab-after-page-ideo-narrow': ('page', 'MarkerEnd'),
        'kept-tab-after-col-narrow-ideo': ('column', ''),
        'kept-tab-after-page-narrow-only': ('page', 'MarkerEnd'),
        'kept-tab-after-col-narrow-only': ('column', ''),
        'kept-tab-after-br-narrow-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-narrow': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-narrow-pair': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-nbsp': ('line', 'MarkerEnd'),
        'kept-tab-after-page-ideo-nbsp': ('page', 'MarkerEnd'),
        'kept-tab-after-col-nbsp-ideo': ('column', ''),
        'kept-tab-after-br-narrow-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-fig-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-nbsp-ideo': ('line', 'MarkerEnd'),
        'kept-tab-after-br-wide-blanks': ('line', 'MarkerEnd'),
        'kept-tab-after-br-ideo-only': ('line', 'MarkerEnd'),
        'kept-tab-after-br-wide-fig': ('line', 'MarkerEnd'),
        'kept-tab-after-br-fig-wide': ('line', 'MarkerEnd'),
        'kept-tab-after-br-nbsp-thin': ('line', 'MarkerEnd'),
        'kept-tab-after-page-nbsp': ('page', 'MarkerEnd'),
        'kept-tab-after-col-wide-blanks': ('column', ''),
        'kept-tab-after-br-nbsp-empty': ('line', ''),
        'kept-tab-after-br-mixed': ('line', 'MarkerEnd'),
        'kept-tab-after-col-nbsp': ('column', ''),
        'kept-tab-after-page-fig': ('page', 'MarkerEnd'),
        'kept-tab-after-br-ascii': ('line', 'MarkerEnd'),
        'kept-tab-after-br-nbsp': ('line', 'MarkerEnd'),
        'kept-tab-after-col-fig': ('column', ''),
        'kept-tab-after-page-wide': ('page', 'MarkerEnd'),
        'kept-tab-after-col-empty': ('column', ''),
        'kept-tab-after-page-empty': ('page', ''),
        'kept-tab-after-page-no-tab': ('page', 'MarkerEnd'),
        'kept-tab-after-col-no-tab': ('column', 'MarkerEnd'),
        'kept-tab-after-br-wide-text': ('line', 'Continuation Continuation Continuation Continuation Continuation Continuation Continuation Continuation Continuation Continuation'),
        'kept-tab-after-br-behind': ('line', 'Marker'),
        'kept-tab-after-col-default': ('column', 'Marker'),
        'kept-tab-after-col-behind': ('column', 'Marker'),
        'kept-tab-after-br-left-near': ('line', 'Marker'),
        'kept-tab-after-br-left-center': ('line', 'Marker'),
        'kept-tab-after-br-right': ('line', 'Marker'),
        'kept-tab-after-br-decimal': ('line', 'Marker'),
        'kept-tab-after-col-left-near': ('column', 'Marker'),
        'kept-tab-after-col-left-center': ('column', 'Marker'),
        'kept-tab-after-col-right': ('column', 'Marker'),
        'kept-tab-after-col-decimal': ('column', 'Marker'),
    }
    closing_position_tabs = {
        'kept-tab-two-left': 'left',
        'kept-tab-two-center': 'center',
    }
    for case, reference, indents, spaces, closing_space, closing_tab_text in picture_position_tab_ending_variants(kind):
        yield from generate_bordered_pictures(
            output, cases=(case,), column_widths=(7440, 4440, 4560), space=6,
            picture_line_spacing=(640, 'exact'), keep_picture_lines=True, keep_picture_next=True,
            disable_widow_control=True, opening_tab=True, opening_position_tab='right',
            opening_position_tab_reference=reference, picture_side_indents=indents,
            opening_tab_field_text='With pictures' + spaces,
            closing_space=closing_space, closing_tab_text=closing_tab_text,
            closing_tab_stops=tab_stops.get(kind, ()), closing_position_tab=closing_position_tabs.get(kind),
            closing_tab_break=closing_tab_breaks.get(kind),
        )


def insert_picture_column_break(xml, where, count=1, kinds=None):
    picture_text = xml.index('Paint order sample line 2')
    property_end = xml.index('</w:pPr>', xml.rindex('<w:pPr>', 0, picture_text)) + len('</w:pPr>')
    paragraph_end = xml.index('</w:p>', picture_text)
    if where == 'leading':
        offset = property_end
    else:
        pictures = tuple(re.finditer(r'<wp:inline(?=[\s>])', xml[picture_text:paragraph_end]))
        assert len(pictures) == 2
        if where in ('before-first-picture', 'between'):
            picture = pictures[0 if where == 'before-first-picture' else 1]
            offset = xml.rindex('<w:r>', property_end, picture_text + picture.start())
        else:
            offset = xml.rindex('<w:r>', property_end, xml.index(' Closing ', picture_text, paragraph_end))
    marks = ''.join(
        f'<w:r><w:br w:type="{kind}"/></w:r>' for kind in (kinds or ('column',) * count)
    )
    return xml[:offset] + marks + xml[offset:]


def generate_bordered_pictures(
    output, fixtures=FIXTURES, *, cases=None, space=2, column_layout=None, column_widths=None,
    disable_widow_control=False, column_break=None, column_break_count=1, column_break_kinds=None,
    separated_breaks=(), picture_line_spacing=None, keep_picture_lines=False,
    uniform_columns=False, keep_picture_next=False, omit_inline_pictures=False,
    successor_exact_line_pitch=None, opening_tab=False, opening_tab_stop=None,
    picture_side_indents=None,
    opening_tab_alignment="left",
    opening_tab_field_text=None,
    opening_position_tab=None, opening_position_tab_reference="margin",
    closing_space=None, closing_tab_text=None, closing_tab_stops=(), closing_position_tab=None,
    closing_tab_break=None,
):
    if cases is None:
        cases = bordered_picture_variants()
    for name, seed, mode, height in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        paragraphs = tuple(re.finditer(r'<w:p>.*?</w:p>', xml, re.S))
        assert len(paragraphs) == 4, name
        assert all(f'Paint order sample line {i}' in p[0] for i, p in enumerate(paragraphs, 1))
        targets = {'bottom': (1,), 'box': (1,), 'join-before': (0, 1), 'join-after': (1, 2)}
        edges = ('bottom',) if mode == 'bottom' else ('top', 'left', 'bottom', 'right', 'between')
        edge_spacing = space if isinstance(space, dict) else dict.fromkeys(edges, space)
        borders = '<w:pBdr>' + ''.join(
            BORDER.format(edge, edge_spacing.get(edge, 0), BORDER_INK) for edge in edges
        ) + '</w:pBdr>'
        for index in reversed(targets[mode]):
            paragraph = paragraphs[index]
            anchor = next(
                (tag for tag in ('<w:widowControl w:val="0"/>', '<w:keepNext/>') if tag in paragraph[0]),
                '<w:pPr>',
            )
            changed = paragraph[0].replace(anchor, anchor + borders, 1)
            assert changed != paragraph[0], name
            xml = xml[:paragraph.start()] + changed + xml[paragraph.end():]
        xml, count = re.subn(
            r'(<w:pgSz w:w="12240" w:h=")\d+(")', lambda m: m[1] + str(height * 20) + m[2], xml
        )
        assert count == 1, name
        if column_widths is not None:
            columns = '<w:cols w:space="720"/>'
            assert xml.count(columns) == 1, name
            children = ''.join(
                f'<w:col w:w="{width}" w:space="{720 if index + 1 < len(column_widths) else 0}"/>'
                for index, width in enumerate(column_widths)
            )
            column_count = len(column_widths)
            replacement = f'<w:cols w:num="{column_count}" w:equalWidth="0" w:space="720">{children}</w:cols>'
            if uniform_columns:
                assert len(set(column_widths)) == 1, name
                replacement = f'<w:cols w:num="{column_count}" w:space="720"/>'
            page_width = sum(column_widths) + 2640 + 720 * (column_count - 1)
            xml = xml.replace(columns, replacement)
            xml = xml.replace('<w:pgSz w:w="12240"', f'<w:pgSz w:w="{page_width}"', 1)
        elif column_layout is not None:
            columns = '<w:cols w:space="720"/>'
            assert xml.count(columns) == 1, name
            count = 3 if column_layout == 'three-columns' else 2
            xml = xml.replace(columns, f'<w:cols w:space="720" w:num="{count}"/>')
            page_width = {'wide-columns': 18400, 'three-columns': 17400}.get(column_layout)
            if page_width is not None:
                xml = xml.replace('<w:pgSz w:w="12240"', f'<w:pgSz w:w="{page_width}"', 1)
        if column_layout == 'split-columns' or disable_widow_control:
            picture_text = xml.index('Paint order sample line 2')
            properties_end = xml.rindex('<w:pPr>', 0, picture_text) + len('<w:pPr>')
            xml = xml[:properties_end] + '<w:widowControl w:val="0"/>' + xml[properties_end:]
        if column_break is not None:
            xml = insert_picture_column_break(xml, column_break, column_break_count, column_break_kinds)
        for where, kind in separated_breaks:
            xml = insert_picture_column_break(xml, where, kinds=(kind,))
        if picture_line_spacing is not None:
            pitch, rule = picture_line_spacing
            text = xml.index('Paint order sample line 2')
            start = xml.rindex('<w:pPr>', 0, text)
            end = xml.index('</w:pPr>', start)
            properties, count = re.subn(
                r'w:line="\d+" w:lineRule="auto"', f'w:line="{pitch}" w:lineRule="{rule}"', xml[start:end],
            )
            assert count == 1, name
            xml = xml[:start] + properties + xml[end:]
        if keep_picture_next or keep_picture_lines:
            text = xml.index('Paint order sample line 2')
            start = xml.rindex('<w:pPr>', 0, text) + len('<w:pPr>')
            keep = ('<w:keepNext/>' if keep_picture_next else '')
            keep += '<w:keepLines/>' if keep_picture_lines else ''
            xml = xml[:start] + keep + xml[start:]
        if omit_inline_pictures:
            xml, count = re.subn(r'<w:drawing>.*?</w:drawing>', '', xml, flags=re.S)
            assert count == 2, name
        if successor_exact_line_pitch is not None:
            marker = xml.index('Paint order sample line 3')
            start = xml.rindex('<w:pPr>', 0, marker)
            end = xml.index('</w:pPr>', start)

            def update_spacing(match):
                spacing = re.sub(r' w:(?:line|lineRule)="[^"]*"', '', match[0])
                return f'{spacing[:-2]} w:line="{successor_exact_line_pitch}" w:lineRule="exact"/>'

            properties, count = re.subn(r'<w:spacing[^/>]*/>', update_spacing, xml[start:end])
            assert count == 1, name
            xml = xml[:start] + properties + xml[end:]
        if opening_tab:
            control = '<w:tab/>'
            if opening_position_tab is not None:
                control = (
                    f'<w:ptab w:alignment="{opening_position_tab}" '
                    f'w:relativeTo="{opening_position_tab_reference}" w:leader="none"/>'
                )
            xml, count = re.subn(r'( Opening </w:t>)', lambda match: match[1] + control, xml, count=1)
            assert count == 1, name
            if opening_tab_stop is not None:
                text = xml.index('Paint order sample line 2')
                start = xml.rindex('<w:pPr>', 0, text)
                spacing = xml.index('<w:spacing ', start)
                tabs = f'<w:tabs><w:tab w:val="{opening_tab_alignment}" w:pos="{opening_tab_stop}"/></w:tabs>'
                xml = xml[:spacing] + tabs + xml[spacing:]
        if picture_side_indents is not None:
            left, right, *first_line = picture_side_indents
            indent_attributes = f'w:left="{left}" w:right="{right}"'
            if first_line:
                offset, = first_line
                attribute = 'hanging' if offset < 0 else 'firstLine'
                indent_attributes += f' w:{attribute}="{abs(offset)}"'
            text = xml.index('Paint order sample line 2')
            start = xml.rindex('<w:pPr>', 0, text)
            end = xml.index('</w:pPr>', start)
            properties = xml[start:end]
            assert '<w:ind ' not in properties, name
            properties, count = re.subn(
                r'(<w:spacing[^/>]*/>)', rf'\1<w:ind {indent_attributes}/>', properties,
            )
            assert count == 1, name
            xml = xml[:start] + properties + xml[end:]
        if opening_tab_field_text is not None:
            assert xml.count(' With pictures ') == 1, name
            xml = xml.replace(' With pictures ', f' {escape(opening_tab_field_text)} ')
        if closing_space is not None:
            closing = '<w:t xml:space="preserve"> Closing </w:t>'
            assert xml.count(closing) == 1, name
            replacement = f'<w:t xml:space="preserve"> Closing{escape(closing_space)}</w:t>'
            if closing_tab_break is not None:
                break_type, prefix = closing_tab_break
                replacement += '<w:br/>' if break_type == 'line' else f'<w:br w:type="{break_type}"/>'
                space = ' xml:space="preserve"' if prefix and prefix.isspace() else ''
                replacement += f'<w:t{space}>{escape(prefix)}</w:t>'
            if closing_tab_text is not None:
                if closing_position_tab is None:
                    replacement += '<w:tab/>'
                else:
                    replacement += (
                        f'<w:ptab w:alignment="{closing_position_tab}" w:relativeTo="margin" w:leader="none"/>'
                    )
                if closing_tab_text:
                    replacement += f'<w:t>{escape(closing_tab_text)}</w:t>'
            xml = xml.replace(closing, replacement)
        if closing_tab_stops:
            field = xml.index(' With pictures')
            properties = xml.rindex('<w:pPr>', 0, field)
            properties_end = xml.index('</w:pPr>', properties)
            spacing = xml.index('<w:spacing ', properties, properties_end)
            tabs = ''.join(
                f'<w:tab w:val="{alignment}" w:pos="{position}"/>'
                for alignment, position in closing_tab_stops
            )
            tabs = f'<w:tabs>{tabs}</w:tabs>'
            xml = xml[:spacing] + tabs + xml[spacing:]
        parts['word/document.xml'] = xml.encode()
        write(output / (name + '.docx'), parts)
        yield name



def is_border_fit_regression(case):
    _, seed, mode, height = case
    return (
        height == 153 and mode == 'bottom'
        or height in (147, 153) and mode in ('box', 'join-after')
        or height == 163 and mode == 'join-before'
        or '-auto-480-' in seed and (
            height == 163 and mode in ('bottom', 'box', 'join-after')
            or height == 173 and mode == 'join-before'
        )
    )
