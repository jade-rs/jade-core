"""Generate isolated Word paragraph boxes with mixed one- and two-stroke rules."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / 'public/fixtures'
COLOURS = {
    'top': '4F81BD', 'bottom': 'C0504D', 'left': '548235', 'right': '7030A0', 'between': 'BF9000',
}


def mixed_box_variants():
    for sides, indent, width, space in product(
            ('horizontal', 'vertical', 'top'), ('flush', 'indent'), (8, 16), (0, 4)):
        suffix = f'{indent}-size{width}-space{space}'
        seed = f'word-windows-edge-paragraph-border-box-{suffix}'
        yield seed, f'word-windows-edge-paragraph-mixed-box-{sides}-{suffix}', sides


def rtl_mixed_box_variants():
    for (alignment, indent), sides in product(
            (('left', 'legacy'), ('end', 'logical')), ('horizontal', 'vertical', 'top')):
        seed = f'word-windows-edge-rtl-paragraph-outline-{alignment}-{indent}-compat15'
        yield seed, f'{seed}-mixed-{sides}', sides


def generate_mixed_boxes(output, fixtures=FIXTURES, *, variants=mixed_box_variants):
    for seed, name, sides in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        selected = {'horizontal': 'top|bottom', 'vertical': 'left|right', 'top': 'top'}[sides]
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(rf'(<w:(?:{selected}) w:val=)"single"', r'\1"double"', xml)
        if count != (1 if sides == 'top' else 2):
            raise ValueError(f'Unexpected border pattern in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def double_separator_variants():
    for mode, indent, width, space in product(
            ('single-box', 'double-box'), ('flush', 'indent'), (8, 16), (0, 4)):
        seed = f'word-windows-edge-paragraph-border-groups-between-{indent}-size8-space{space}'
        name = f'word-windows-edge-paragraph-double-separator-{mode}-{indent}-size{width}-space{space}'
        yield seed, name, mode, width


def generate_double_separators(output, fixtures=FIXTURES):
    for seed, name, mode, width in double_separator_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        selected = 'between' if mode == 'single-box' else 'top|bottom|left|right|between'

        def rewrite(box):
            rules = box[0].replace('w:sz="8"', f'w:sz="{width}"')
            return re.sub(rf'(<w:(?:{selected}) w:val=)"single"', r'\1"double"', rules)

        xml, count = re.subn(r'<w:pBdr>.*?</w:pBdr>', rewrite, parts['word/document.xml'].decode())
        if count != 3:
            raise ValueError(f'Expected three grouped paragraphs in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def double_box_spacing_variants():
    for mode, width, space in product(('single', 'absent'), (8, 16), (0, 4)):
        seed = f'word-windows-edge-paragraph-double-separator-double-box-flush-size{width}-space{space}'
        name = f'word-windows-edge-paragraph-double-box-{mode}-separator-size{width}-space{space}'
        yield seed, name, mode


def generate_double_box_spacing(output, fixtures=FIXTURES):
    for seed, name, mode in double_box_spacing_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml, count = re.subn(
            rb'<w:between w:val="double"[^>]+/>',
            lambda m: m[0].replace(b'w:val="double"', b'w:val="single"') if mode == 'single' else b'',
            parts['word/document.xml'],
        )
        if count != 3:
            raise ValueError(f'Expected three grouped borders in {seed}')
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name


def coloured_variants():
    variants = {
        'single': 'border-box', 'double': 'double-borders-box',
        'mixed': 'mixed-box-horizontal', 'group': 'double-separator-double-box',
    }
    for (group, source), width, spacing in product(variants.items(), (8, 16), (0, 4)):
        seed = f'word-windows-edge-paragraph-{source}-indent-size{width}-space{spacing}'
        name = f'word-windows-edge-paragraph-colour-{group}-size{width}-space{spacing}'
        yield seed, name, group


def generate_coloured_boxes(output, fixtures=FIXTURES):
    for seed, name, group in coloured_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {n: archive.read(n) for n in archive.namelist()}
        xml, count = re.subn(
            r'(<w:(top|bottom|left|right|between) w:val="[^"]+"[^>]*w:color=)"4F81BD"',
            lambda m: m[1] + '"' + COLOURS[m[2]] + '"',
            parts['word/document.xml'].decode(),
        )
        if count != (15 if group == 'group' else 4):
            raise ValueError(f'Expected paragraph edge colours in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for generate in (generate_mixed_boxes, generate_double_separators, generate_double_box_spacing):
        for name in generate(FIXTURES):
            print(name)
    for name in generate_mixed_boxes(FIXTURES, variants=rtl_mixed_box_variants):
        print(name)
    for name in generate_coloured_boxes(FIXTURES):
        print(name)
