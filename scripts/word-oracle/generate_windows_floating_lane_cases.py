"""Generate square-wrapped Word text with narrow lanes by the frame edge."""

from pathlib import Path
from zipfile import ZipFile

from generate_windows_floating_clear_cases import PREFIX as CLEAR_PREFIX
from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-floating-lanes-'
GAPS_PT = (16, 17.8, 18, 18.2, 24, 30)
SIDES = ('left', 'right')


def generate(fixtures):
    for mode in MODES:
        source = ROOT / 'public/fixtures' / f'{CLEAR_PREFIX}center-none-compat{mode}.docx'
        with ZipFile(source) as archive:
            parts = {name: archive.read(name) for name in archive.namelist()}
        text = parts['word/document.xml']
        for old, new in (
            (b'Floating Square Wrap Clear Break', b'Title'),
            (b'Short line one.', b'A A A A A A A A'),
            (b'Short line two.', b'B B B B B B B B'),
        ):
            if text.count(old) != 1:
                raise ValueError('Expected one sample string in the clearance seed')
            text = text.replace(old, new)
        anchor = b'<wp:align>center</wp:align>'
        if text.count(anchor) != 1:
            raise ValueError('Expected the centred floating shape')
        for side in SIDES:
            for gap in GAPS_PT:
                # Right placement uses the seed's 496.8pt frame less a
                # 144pt shape and the 10.8pt right wrap distance.
                offset = gap if side == 'left' else 342 - gap
                placement = f'<wp:posOffset>{round(offset * 12700)}</wp:posOffset>'.encode()
                parts['word/document.xml'] = text.replace(anchor, placement)
                name = f'{PREFIX}{side}-{round(gap * 10):03d}-compat{mode}.docx'
                write(fixtures / name, parts)
                yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
