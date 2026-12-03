"""Generate isolated Word paragraph boxes with mixed one- and two-stroke rules."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / 'public/fixtures'


def mixed_box_variants():
    for sides, indent, width, space in product(
            ('horizontal', 'vertical', 'top'), ('flush', 'indent'), (8, 16), (0, 4)):
        suffix = f'{indent}-size{width}-space{space}'
        seed = f'word-windows-edge-paragraph-border-box-{suffix}'
        yield seed, f'word-windows-edge-paragraph-mixed-box-{sides}-{suffix}', sides


def generate_mixed_boxes(output, fixtures=FIXTURES):
    for seed, name, sides in mixed_box_variants():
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


if __name__ == '__main__':
    for name in generate_mixed_boxes(FIXTURES):
        print(name)
