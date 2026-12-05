from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

MULTIPLES = (180, 276, 360, 480)
ALIGNMENTS = ('baseline', 'top', 'center', 'bottom')


def proportional_variants(pictures):
    for pitch, alignment in product(MULTIPLES, ALIGNMENTS):
        if pictures:
            for height in (8, 28):
                seed = f'word-windows-inline-pair-single-align-{alignment}-{height}'
                yield f'word-windows-inline-pair-auto-{pitch}-align-{alignment}-{height}', seed, pitch, alignment
        else:
            seed = f'word-windows-text-single-align-{alignment}'
            yield f'word-windows-text-auto-{pitch}-align-{alignment}', seed, pitch, alignment


def generate_proportional(output, pictures, fixtures=FIXTURES):
    for name, seed, pitch, _ in proportional_variants(pictures):
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        spacing = 'w:line="240" w:lineRule="auto"'
        assert xml.count(spacing) == 1, name
        parts['word/document.xml'] = xml.replace(
            spacing, f'w:line="{pitch}" w:lineRule="auto"', 1,
        ).encode()
        write(output / (name + '.docx'), parts)
        yield name
