"""Generate isolated patterned paragraph borders for Windows Word."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / 'public/fixtures'
PREFIX = 'word-windows-edge-paragraph-'
PATTERNS = ('dotted', 'dashed', 'dotDash')
SMALL_GAP_PATTERNS = ('dashSmallGap',)


def patterned_variants(patterns=PATTERNS):
    for pattern, side, indent, width in product(
            patterns, ('top', 'bottom'), ('flush', 'indent'), (8, 16)):
        suffix = f'{side}-{indent}-size{width}-space4'
        yield f'{PREFIX}border-{suffix}', f'{PREFIX}pattern-{pattern.lower()}-{suffix}', pattern


def generate(output, fixtures=FIXTURES, *, patterns=PATTERNS):
    for seed, name, pattern in patterned_variants(patterns):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {n: archive.read(n) for n in archive.namelist()}
        xml, count = re.subn(r'(<w:(?:top|bottom) w:val=)"single"', rf'\1"{pattern}"',
                             parts['word/document.xml'].decode())
        if count != 1:
            raise ValueError(f'Expected one paragraph edge in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate(FIXTURES, patterns=PATTERNS + SMALL_GAP_PATTERNS):
        print(name)
