"""Measure narrow text segments beside a Windows Word picture contour."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def contour_side_gap_variants():
    for wrap, gap in product(('tight', 'through'), (0, 3, 6, 7, 8, 9, 12, 15, 18, 21, 30)):
        seed = f'word-windows-edge-text-anchor-flow-{wrap}-narrow0-case1'
        yield f'word-windows-edge-contour-side-gap-{wrap}-{gap}pt', seed, gap * 10, 'A'
    for label, tenths in (('4', 40), ('5', 50), ('6', 60), ('7', 70), ('8', 80), ('8p5', 85), ('8p9', 89), ('9', 90)):
        yield (f'word-windows-edge-contour-side-gap-tight-i-{label}pt',
               'word-windows-edge-text-anchor-flow-tight-narrow0-case1', tenths, 'I')


def generate_contour_side_gaps(output, fixtures=FIXTURES):
    for name, seed, gap, letter in contour_side_gap_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        for axis, emu in (('H', 914400 + gap * 1270), ('V', 1828800)):
            xml = re.sub(
                rf'<wp:position{axis}\b.*?</wp:position{axis}>',
                f'<wp:position{axis} relativeFrom="page"><wp:posOffset>{emu}</wp:posOffset></wp:position{axis}>',
                xml,
            )
        for index in range(1, 6):
            marker = f'Following paragraph {index}: one two three four five six seven eight nine ten'
            assert xml.count(marker) == 1
            xml = xml.replace(marker, f'{letter} B C D E F G H I J K L M N O P Q R S T U V W X Y Z sample {index}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name
