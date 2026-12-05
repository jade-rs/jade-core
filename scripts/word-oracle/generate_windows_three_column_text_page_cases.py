import re
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

def variants(clipped):
    heights = (182,) if clipped else (196, 212, 238)
    for width, flow, height in product(('equal', 'unequal'), ('direct', 'after-column'), heights):
        name = f'word-windows-text-page-three-columns-{flow}-{width}-{height}'
        source = 'word-windows-continuous-text-page-embedded-low-first-equal'
        if flow == 'after-column':
            source = 'word-windows-continuous-text-page-then-column-embedded-equal'
        yield name, source, width, height

def generate(output, cases, fixtures=FIXTURES):
    for name, source, width, height in cases:
        parts = read_seed(fixtures, source)
        data = parts['word/document.xml']
        cols = list(re.finditer(rb'<w:cols(?:\s[^<>]*)?/>',data))
        assert len(cols)==2,name
        equal = b'<w:cols w:space="360" w:num="3"/>'
        unequal = (b'<w:cols w:space="360" w:num="3" w:equalWidth="0">'
                 b'<w:col w:w="2760" w:space="360"/><w:col w:w="3240" w:space="360"/>'
                 b'<w:col w:w="2880" w:space="0"/></w:cols>')
        target = cols[-1]
        data = data[:target.start()]+(equal if width=='equal' else unequal)+data[target.end():]
        assert data.count(b'w:h="15840"')==2,name
        parts['word/document.xml'] = data.replace(b'w:h="15840"',f'w:h="{height*20}"'.encode())
        write(output / (name + '.docx'), parts)
        yield name


def control_variants(clipped):
    return (case for case in variants(clipped) if '-direct-' in case[0] or case[-1] == 238)


def generate_three_column_controls(output, fixtures=FIXTURES):
    yield from generate(output, control_variants(False), fixtures)


def generate_three_column_clipped_controls(output, fixtures=FIXTURES):
    yield from generate(output, control_variants(True), fixtures)


def fit_variants(clipped):
    return (case for case in variants(clipped) if '-after-column-' in case[0] and case[-1] != 238)


def generate_three_column_fit(output, fixtures=FIXTURES):
    yield from generate(output, fit_variants(False), fixtures)


def generate_three_column_clipped_fit(output, fixtures=FIXTURES):
    yield from generate(output, fit_variants(True), fixtures)


def final_column_variants():
    for width, height in product(('equal', 'unequal'), (196, 212, 238)):
        name = f'word-windows-text-page-three-columns-final-column-{width}-{height}'
        source = f'word-windows-text-page-three-columns-after-column-{width}-{height}'
        yield name, source


def generate_three_column_final_column(output, fixtures=FIXTURES):
    for name, source in final_column_variants():
        parts = read_seed(fixtures, source)
        marker = b'<w:br w:type="column"/>'
        xml = parts['word/document.xml']
        assert xml.count(marker) == 1, name
        parts['word/document.xml'] = xml.replace(marker, marker * 2)
        write(output / (name + '.docx'), parts)
        yield name
