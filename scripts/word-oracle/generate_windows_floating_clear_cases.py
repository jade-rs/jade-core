"""Build floating square-wrap break clearance comparisons."""

from itertools import chain
from pathlib import Path
from zipfile import ZipFile

from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-floating-clear-'
SIDES = ('left', 'right')
CLEARS = ('all', 'left', 'right', 'none')
SIDE_CLEARS = ('left', 'right')
SWEEP_OFFSETS_PT = (0, 1, 6, 18, 30, 72, 120, 176.4, 240, 300, 322.8, 334.8, 346.8, 351.8, 352.8)


def positions():
    for side in (*SIDES, 'center'):
        yield side, f'<wp:align>{side}</wp:align>', CLEARS
    # Centre of the seed's margin frame and offsets of half a point either way.
    for index, offset in enumerate((2233930, 2240280, 2246630)):
        yield f'offset{index}', f'<wp:posOffset>{offset}</wp:posOffset>', SIDE_CLEARS


def sweep_positions():
    for offset in SWEEP_OFFSETS_PT:
        yield (
            f'offset{round(offset * 10):04d}',
            f'<wp:posOffset>{round(offset * 12700)}</wp:posOffset>',
            SIDE_CLEARS,
        )


def generate(fixtures, placements=None):
    with ZipFile(fixtures / 'floating-square-wrap-clear-break.docx') as z:
        base = {name: z.read(name) for name in z.namelist() if not name.endswith('/')}
    document = base['word/document.xml'].decode()
    stop = '<wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH>'
    setting = '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"/>'
    original = base['word/settings.xml'].decode()
    if any(text.count(needle) != 1 for text, needle in (
         (document, stop), (document, 'w:clear="all"'), (original, setting))):
        raise ValueError('The clearance sample structure changed')
    selected_positions = positions() if placements is None else placements
    for position, alignment, clears in selected_positions:
        anchor = f'<wp:positionH relativeFrom="margin">{alignment}</wp:positionH>'
        for clear in clears:
            for mode in MODES:
                parts = dict(base)
                xml = document.replace(stop, anchor).replace('w:clear="all"', f'w:clear="{clear}"')
                parts['word/document.xml'] = xml.encode()
                parts['word/settings.xml'] = original.replace(setting, setting.replace('w:val="14"',f'w:val="{mode}"')).encode()
                name = f'{PREFIX}{position}-{clear}-compat{mode}.docx'
                write(fixtures / name, parts)
                yield name


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures', chain(positions(), sweep_positions())):
        print(name)
