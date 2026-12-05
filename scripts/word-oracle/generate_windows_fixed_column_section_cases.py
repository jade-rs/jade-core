

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

COLS = '<w:cols w:num="2" w:space="720"/>'
PREFIX = 'word-windows-edge-fixed-top-bottom-flow-column-leading-compat15-'
CASES = (
    'single-column-relative-anchor0', 'single-column-relative-anchor1',
    'page-column-relative-anchor1', 'page-column-relative-anchor2',
    'page-then-column-relative-anchor1', 'page-then-column-relative-anchor2',
)

def uneven_columns(first):
    second = 8880-first
    return (f'<w:cols w:num="2" w:space="720" w:equalWidth="0">'
            f'<w:col w:w="{first}" w:space="720"/><w:col w:w="{second}" w:space="0"/></w:cols>')

def cases():
    for kind, width, endings in (
        ('unequal-wide-first', 5400, CASES),
        ('unequal-narrow-first', 3360, CASES),
        ('mirrored-unequal', 5400, CASES),
    ):
        for ending in endings:
            yield kind, width, PREFIX+ending

def generate(output, variants=cases, fixtures=FIXTURES):
    for kind, width, seed in variants():
        name=seed+'-'+kind
        parts=read_seed(fixtures, seed)
        text=parts['word/document.xml'].decode()
        assert COLS in text, name
        text=text.replace(COLS,uneven_columns(width),1)
        if kind.startswith('mirrored'):
            settings=parts['word/settings.xml'].decode()
            settings=settings.replace('<w:proofState','<w:mirrorMargins/><w:proofState',1)
            parts['word/settings.xml']=settings.encode()
        parts['word/document.xml']=text.encode()
        write(output/f'{name}.docx',parts)
        yield name

def unequal_variants():
    yield from (case for case in cases() if case[0].startswith('unequal-'))


def mirrored_variants():
    yield from (case for case in cases() if case[0].startswith('mirrored-'))


def generate_unequal_column_drawing_cases(output, fixtures=FIXTURES):
    yield from generate(output, unequal_variants, fixtures)


def generate_mirrored_column_drawing_cases(output, fixtures=FIXTURES):
    yield from generate(output, mirrored_variants, fixtures)
