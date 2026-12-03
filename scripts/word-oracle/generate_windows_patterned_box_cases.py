"""Generate Word paragraph boxes with patterned borders."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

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


if __name__ == '__main__':
    for name in generate_boxes(FIXTURES):
        print(name)
