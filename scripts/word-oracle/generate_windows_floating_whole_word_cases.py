"""Generate Windows Word square-wrap controls for words of different widths."""

from pathlib import Path
from zipfile import ZipFile

from generate_windows_floating_clear_cases import MODES, PREFIX as CLEAR_PREFIX
from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-floating-whole-word-'
CASES = (
    ('center64', 64, 24, b'', None),
    ('center72', 72, 24, b'', None),
    ('center73', 73, 24, b'', None),
    ('center86', 86, 24, b'', None),
    ('fits-center', 72, 16, b'', None),
    ('fits-page', 72, 40, b'', None),
    ('splits-page', 72, 60, b'', None),
    ('splits-page-twice', 72, 90, b'', None),
    ('after-short-word', 72, 24, b'First ', None),
    ('wide-after-short-word', 72, 60, b'First ', None),
    ('fits-far-side', 72, 26, b'', 30),
    ('left-margin', 72, 40, b'', 0),
    ('right-margin', 72, 40, b'', 352.8),
)


def generate(fixtures, seeds=None):
    seeds = fixtures if seeds is None else seeds
    for mode in MODES:
        seed = seeds / f'{CLEAR_PREFIX}center-none-compat{mode}.docx'
        with ZipFile(seed) as archive:
            parts = {name: archive.read(name) for name in archive.namelist()}
        document = parts['word/document.xml']
        for label, height, count, prefix, offset in CASES:
            text = document
            for old, new, occurrences in (
                (b'Floating Square Wrap Clear Break', b'Title', 1),
                (b'Short line one.', prefix + b'W' * count, 1),
                (b'cy="914400"', f'cy="{height * 12700}"'.encode(), 2),
            ):
                if text.count(old) != occurrences:
                    raise ValueError('The square-wrap seed structure changed')
                text = text.replace(old, new)
            if offset is not None:
                text = text.replace(
                    b'<wp:align>center</wp:align>',
                    f'<wp:posOffset>{round(offset * 12700)}</wp:posOffset>'.encode(),
                )
            parts['word/document.xml'] = text
            name = f'{PREFIX}{label}-compat{mode}.docx'
            write(fixtures / name, parts)
            yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
