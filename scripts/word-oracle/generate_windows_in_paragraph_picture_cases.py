"""Probe wrapping when a picture can overlap the paragraph containing its anchor."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def in_paragraph_picture_variants():
    for wrap, offset, case in product(('square', 'top-bottom'), (0, 18), (1, 2)):
        yield (f'word-windows-edge-in-paragraph-picture-{wrap}-offset{offset}-case{case}',
               f'word-windows-edge-text-anchor-flow-{wrap}-narrow1-case{case}', offset)


def generate_in_paragraph_pictures(output, fixtures=FIXTURES):
    for name, seed, offset in in_paragraph_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml']
        assert xml.count(b'<wp:posOffset>762000</wp:posOffset>') == 1
        replacement = f'<wp:posOffset>{offset * 12700}</wp:posOffset>'.encode()
        parts['word/document.xml'] = xml.replace(b'<wp:posOffset>762000</wp:posOffset>', replacement)
        write(output / f'{name}.docx', parts)
        yield name
