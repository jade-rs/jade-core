"""Generate Windows Word autofit controls for curved and triangular frames."""

from pathlib import Path
from zipfile import ZipFile

from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write
from generate_windows_textbox_autofit_cases import PREFIX as SEED_PREFIX

ROOT = Path(__file__).resolve().parents[2]
PREFIX = SEED_PREFIX + 'preset-'


def cases():
    for shape in ('roundRect', 'triangle', 'ellipse'):
        for height in ('short', 'tall'):
            yield f'{shape.lower()}-{height}', shape, height


def generate(fixtures):
    for mode in MODES:
        for name, shape, height in cases():
            source = ROOT / 'public/fixtures' / f'{SEED_PREFIX}{height}-compat{mode}.docx'
            with ZipFile(source) as archive:
                parts = {path: archive.read(path) for path in archive.namelist()}
            original = b'<a:prstGeom prst="rect">'
            xml = parts['word/document.xml']
            if xml.count(original) != 1:
                raise ValueError('Expected one rectangular seed frame')
            parts['word/document.xml'] = xml.replace(original, f'<a:prstGeom prst="{shape}">'.encode())
            name = f'{PREFIX}{name}-compat{mode}.docx'
            write(fixtures / name, parts)
            yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
