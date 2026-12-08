from itertools import product
import re
from pathlib import Path

from generate_windows_flexible_line_alignment_cases import generate_picture_line
from generate_windows_inline_picture_pair_cases import exact_alignment_run_properties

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


def proportional_picture_only_variants():
    for pitch, height, alignment in product((180, 276, 360, 480), (8, 28),
                                            ('baseline', 'top', 'center', 'bottom')):
        yield f'word-windows-inline-pair-auto-{pitch}-picture-only-{alignment}-{height}', pitch, height, alignment


def generate_proportional_picture_only(output, fixtures=FIXTURES):
    from tempfile import TemporaryDirectory

    with TemporaryDirectory() as temp:
        rendered = Path(temp)
        by_name = {name: (pitch, height, alignment)
                   for name, pitch, height, alignment in proportional_picture_only_variants()}
        cases = ((name, '', 0, height, 'single', alignment)
                 for name, (_, height, alignment) in by_name.items())
        for name in generate_picture_line(rendered, fixtures, cases):
            pitch, _, _ = by_name[name]
            parts = read_seed(rendered, name)
            xml = parts['word/document.xml'].decode()
            spacing = 'w:line="240" w:lineRule="auto"'
            assert xml.count(spacing) == 1, name
            parts['word/document.xml'] = xml.replace(
                spacing, f'w:line="{pitch}" w:lineRule="auto"', 1,
            ).encode()
            write(output / (name + '.docx'), parts)
            yield name


MARK_CASES = (
    ('arial-small', 'Arial', 8, 'top'),
    ('calibri-large', 'Calibri', 16, 'center'),
)


def proportional_picture_mark_variants():
    for (label, font, size, alignment), pitch, height in product(MARK_CASES, (180, 360), (8, 28)):
        seed=f'word-windows-inline-pair-auto-{pitch}-picture-only-{alignment}-{height}'
        yield f'{seed}-mark-{label}', seed, font, size


def generate_proportional_picture_marks(output, fixtures=FIXTURES):
    for name, seed, font, size in proportional_picture_mark_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        marker = xml.index('w:lineRule="auto"')
        end = xml.index('</w:pPr>', marker)
        properties = exact_alignment_run_properties(font, size)
        parts['word/document.xml'] = (xml[:end] + properties + xml[end:]).encode()
        write(output / (name+'.docx'), parts)
        yield name


PAGE_FIT_CASES = (
    ('word-windows-inline-pair-auto-480-align-baseline-28', 150),
    ('word-windows-inline-pair-auto-480-align-center-28', 147),
    ('word-windows-inline-pair-auto-360-align-top-28', 148),
    ('word-windows-inline-pair-auto-180-align-bottom-28', 146),
    ('word-windows-inline-pair-auto-480-picture-only-baseline-28', 148),
)


def proportional_page_fit_variants():
    for seed, height in PAGE_FIT_CASES:
        yield f'{seed}-page-fit', seed, height


def generate_proportional_page_fit(output, fixtures=FIXTURES):
    for name, seed, height in proportional_page_fit_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgSz w:w="12240" w:h=")15840(")',
                             lambda match: match[1] + str(height * 20) + match[2], xml)
        assert count == 1, name
        parts['word/document.xml'] = xml.encode()
        write(output / (name+'.docx'), parts)
        yield name
