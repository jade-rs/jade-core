"""Generate Windows Word fixtures for the line box of rotated inline pictures."""
from itertools import product
from pathlib import Path
import re

from generate_windows_local_picture_anchor_cases import read_seed
from generate_windows_script_cases import write


SEEDS = Path(__file__).resolve().parents[2] / 'tests/word-oracle/effect-extent-probes'
SEED = 'inline-rotation-30-effect-extent'


def inline_rotation_variants():
    for boundary in (450, 1350, 2250, 3150):
        for angle in (boundary - 1, boundary, boundary + 1):
            whole, tenth = divmod(angle, 10)
            label = f'{whole}p{tenth}' if tenth else str(whole)
            yield f'word-windows-edge-inline-rotation-sector-deg{label}', angle, 'bare'
    for angle, extent in product((0, 30, 90, 270), ('bare', 'asym')):
        yield f'word-windows-edge-inline-picture-deg{angle}-{extent}', angle * 10, extent


def generate_inline_rotations(output, seeds=SEEDS):
    for name, angle, extent in inline_rotation_variants():
        parts = read_seed(seeds, SEED)
        xml = parts['word/document.xml'].decode()
        rotation = f' rot="{angle * 6000}"' if angle else ''
        assert xml.count(' rot="1800000"') == 1
        xml = xml.replace(' rot="1800000"', rotation)
        effect = '' if extent == 'bare' else '<wp:effectExtent l="12700" t="25400" r="38100" b="50800"/>'
        xml, count = re.subn(r'<wp:effectExtent [^>]*/>', effect, xml)
        assert count == 1
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
