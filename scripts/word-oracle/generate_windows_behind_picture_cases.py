"""Generate Windows Word fixtures for behind-text pictures with text-relative anchors."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def behind_text_picture_variants():
    for index in (1, 2, 3, 4):
        yield (f'word-windows-edge-behind-wrapped-picture-case{index}',
               f'word-windows-edge-wrapped-text-anchor-picture-narrow1-case{index}')
    for position, line in product(('top', 'center', 'bottom'), (1, 2)):
        yield (f'word-windows-edge-behind-line-picture-{position}-line{line}',
               f'word-windows-edge-text-relative-picture-line-{position}-line{line}-height18')
    for indent, prefix in product((0, 480), ('zero', 'long')):
        yield (f'word-windows-edge-behind-character-picture-indent{indent}-{prefix}',
               f'word-windows-edge-character-relative-picture-indent{indent}-{prefix}')


def generate_behind_text_pictures(output, fixtures=FIXTURES):
    for name, seed in behind_text_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml']
        assert xml.count(b'behindDoc="0"') == 1
        parts['word/document.xml'] = xml.replace(b'behindDoc="0"', b'behindDoc="1"')
        write(output / f'{name}.docx', parts)
        yield name
