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
        yield f'{base}-lines1-size8', f'{base}-h{horizontal}-v{vertical}', horizontal, vertical, None
    for pattern, width in product(('dashed', 'dotted'), (8, 16)):
        base = f'{PREFIX}pattern-box-{pattern}'
        yield f'{base}-full-lines1-size{width}', f'{base}-dotdash-size{width}', width, width, 'dotDash'


def generate_corners(output, fixtures=FIXTURES):
    for seed, name, horizontal, vertical, vertical_pattern in corner_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}

        def replace(match):
            side, pattern = match.groups()
            if side in ('top', 'bottom'):
                width = horizontal
            else:
                width = vertical
                pattern = vertical_pattern or pattern
            return f'<w:{side} w:val="{pattern}" w:sz="{width}"'

        xml, count = re.subn(
            r'<w:(top|bottom|left|right) w:val="([^"]+)" w:sz="[0-9]+"',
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


if __name__ == '__main__':
    for generate in (generate_boxes, generate_separators, generate_corners):
        for name in generate(FIXTURES):
            print(name)
    for name in generate_boxes(FIXTURES, variants=rtl_box_variants):
        print(name)
