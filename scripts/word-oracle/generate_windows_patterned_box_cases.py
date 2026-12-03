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


def generate_boxes(output, fixtures=FIXTURES):
    for seed, name, pattern, axis, lines in box_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        sides={'horizontal':'top|bottom','vertical':'left|right','full':'top|bottom|left|right'}[axis]
        xml, count = re.subn(rf'(<w:(?:{sides}) w:val=)"single"',rf'\1"{pattern}"',parts['word/document.xml'].decode())
        if count != (4 if axis=='full' else 2):
            raise ValueError(seed)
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
    for generate in (generate_boxes, generate_separators):
        for name in generate(FIXTURES):
            print(name)
