"""Generate Word paragraph boxes with patterned borders."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_mixed_paragraph_border_cases import COLOURS

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / 'public/fixtures'
PREFIX = 'word-windows-edge-paragraph-'
PATTERNS = ('dotted', 'dashed', 'dotDash')


def box_variants():
    for pattern, axis, lines, width in product(PATTERNS, ('horizontal','vertical','full'), (1,2), (8,16)):
        seed = f'{PREFIX}colour-single-size{width}-space4'
        name = f'{PREFIX}pattern-box-{pattern.lower()}-{axis}-lines{lines}-size{width}'
        yield seed,name,pattern,axis,lines


def rtl_box_variants():
    for alignment, axis, pattern in product(
            ('left-legacy', 'end-logical'), ('horizontal', 'vertical', 'full'), ('dashed', 'dotted')):
        seed = f'word-windows-edge-rtl-paragraph-outline-{alignment}-compat15'
        yield seed, f'{seed}-pattern-{pattern}-{axis}', pattern, axis, 1


def generate_boxes(output, fixtures=FIXTURES, *, variants=box_variants):
    for seed, name, pattern, axis, lines in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        sides = {
            'horizontal': {'top', 'bottom'},
            'vertical': {'left', 'right'},
            'full': {'top', 'bottom', 'left', 'right'},
        }[axis]

        def replace(match):
            rule, side = match.group(1, 2)
            if side in sides:
                rule = rule.replace('w:val="single"', f'w:val="{pattern}"')
            return f'{rule}"{COLOURS[side]}"'

        xml, count = re.subn(
            r'(<w:(top|bottom|left|right) w:val="single"[^>]*w:color=)"[0-9A-F]{6}"',
            replace, parts['word/document.xml'].decode(),
        )
        if count != 4:
            raise ValueError(f'Expected four single borders in {seed}')
        if lines==2:
            text='<w:t>Bordered paragraph</w:t>'
            if xml.count(text) != 1:
                raise ValueError(seed)
            xml = xml.replace(text, text + '<w:br/><w:t>Continued paragraph</w:t>')
        parts['word/document.xml']=xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def separator_variants():
    for pattern, width, space in product(PATTERNS, (8, 16), (0, 4)):
        seed = f'{PREFIX}border-groups-between-indent-size8-space{space}'
        name = f'{PREFIX}pattern-separator-{pattern.lower()}-size{width}-space{space}'
        yield seed, name, pattern, width


def corner_variants():
    for pattern, axis, (horizontal, vertical) in product(
            ('dashed', 'dotted'), ('horizontal', 'vertical', 'full'), ((8, 16), (16, 8))):
        base = f'{PREFIX}pattern-box-{pattern}-{axis}'
        widths = {'top': (horizontal, None), 'bottom': (horizontal, None),
                  'left': (vertical, None), 'right': (vertical, None)}
        yield f'{base}-lines1-size8', f'{base}-h{horizontal}-v{vertical}', widths
    for pattern, width in product(('dashed', 'dotted'), (8, 16)):
        base = f'{PREFIX}pattern-box-{pattern}'
        sides = {'left': (width, 'dotDash'), 'right': (width, 'dotDash')}
        yield f'{base}-full-lines1-size{width}', f'{base}-dotdash-size{width}', sides


def one_sided_corner_variants():
    for pattern in ('dashed', 'dotted', 'dotdash'):
        base = f'{PREFIX}pattern-box-{pattern}'
        seed = f'{base}-full-lines1-size8'
        other = 'dashed' if pattern == 'dotted' else 'dotted'
        yield seed, f'{base}-left-wider', {'left': (16, None)}
        yield seed, f'{base}-right-different', {'right': (8, other)}


def mixed_double_variants():
    for pattern, axis, lines, width in product(PATTERNS, ('horizontal', 'vertical'), (1, 2), (8, 16)):
        base = f'{PREFIX}pattern-box-{pattern.lower()}-{axis}-lines{lines}-size{width}'
        double_sides = ('left', 'right') if axis == 'horizontal' else ('top', 'bottom')
        yield base, f'{base}-double', dict.fromkeys(double_sides, (width, 'double'))


def generate_corners(output, fixtures=FIXTURES, *, variants=corner_variants):
    for seed, name, sides in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}

        def replace(match):
            side, pattern, width = match.groups()
            new_width, new_pattern = sides.get(side, (width, None))
            return f'<w:{side} w:val="{new_pattern or pattern}" w:sz="{new_width}"'

        xml, count = re.subn(
            r'<w:(top|bottom|left|right) w:val="([^"]+)" w:sz="([0-9]+)"',
            replace, parts['word/document.xml'].decode(),
        )
        if count != 4:
            raise ValueError(f'Expected four borders in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_separators(output, fixtures=FIXTURES):
    for seed, name, pattern, width in separator_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}

        def replace(match):
            side = match[2]
            value = match[1]
            if side == 'between':
                value = value.replace('w:val="single"', f'w:val="{pattern}"')
            return value.replace('w:sz="8"', f'w:sz="{width}"') + f'"{COLOURS[side]}"'

        xml, count = re.subn(
            r'(<w:(top|bottom|left|right|between) w:val="single"[^>]*w:color=)"4F81BD"',
            replace, parts['word/document.xml'].decode(),
        )
        if count != 15:
            raise ValueError(f'Expected three bordered paragraphs in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def patterned_group_variants():
    for pattern, mode, width in product(PATTERNS, ('sides', 'full', 'double'), (8, 16)):
        name = f'{PREFIX}pattern-group-{pattern.lower()}-{mode}-size{width}'
        yield name, pattern, mode, width


def generate_patterned_groups(output, fixtures=FIXTURES):
    for name, pattern, mode, width in patterned_group_variants():
        with ZipFile(fixtures / f'{PREFIX}colour-group-size{width}-space4.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}

        def replace(match):
            side = match[2]
            if mode == 'double':
                style = pattern if side == 'between' else 'double'
            elif side == 'between':
                style = 'single'
            elif mode == 'full' or side in ('left', 'right'):
                style = pattern
            else:
                style = 'single'
            return match[1] + f'"{style}"'

        xml, count = re.subn(
            r'(<w:(top|bottom|left|right|between) w:val=)"double"',
            replace, parts['word/document.xml'].decode(),
        )
        if count != 15:
            raise ValueError(f'Expected three paragraph boxes in {name}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def patterned_group_spacing_variants():
    for pattern, width in product(PATTERNS, (8, 16)):
        base = f'{PREFIX}pattern-group-{pattern.lower()}'
        seed = f'{base}-full-size{width}'
        for mode in ('unmarked-groups', 'uneven-group-spacing'):
            yield seed, f'{base}-size{width}-{mode}', mode


def generate_group_spacing(output, fixtures=FIXTURES, *, mode=None):
    for seed, name, case in patterned_group_spacing_variants():
        if mode is not None and case != mode:
            continue
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if case == 'unmarked-groups':
            xml, count = re.subn(r'<w:between [^>]+/>', '', xml)
        else:
            xml, count = re.subn(
                r'<w:spacing w:before="160" w:after="200"/>',
                '<w:spacing w:before="360" w:after="80"/>', xml,
            )
        if count != 3:
            raise ValueError(f'Expected three paragraphs in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def group_line_variants():
    for pattern, width in product(PATTERNS, (8, 16)):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}'
        yield seed, f'{seed}-two-lines', None
        yield seed, f'{seed}-matching-divider', pattern


def generate_group_lines(output, fixtures=FIXTURES):
    for seed, name, divider_pattern in group_line_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if divider_pattern:
            xml, count = re.subn(
                r'(<w:between w:val=)"single"', lambda m: f'{m[1]}"{divider_pattern}"', xml,
            )
        else:
            xml, count = re.subn(
                r'<w:t>(?:Bordered|Second|Third) paragraph</w:t>',
                lambda m: m[0] + '<w:br/><w:t>Continuation line</w:t>', xml,
            )
        if count != 3:
            raise ValueError(f'Expected three paragraphs in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for generate in (generate_boxes, generate_separators, generate_corners,
                     generate_patterned_groups, generate_group_spacing, generate_group_lines):
        for name in generate(FIXTURES):
            print(name)
    for name in generate_boxes(FIXTURES, variants=rtl_box_variants):
        print(name)
    for name in generate_corners(FIXTURES, variants=one_sided_corner_variants):
        print(name)
    for name in generate_corners(FIXTURES, variants=mixed_double_variants):
        print(name)
