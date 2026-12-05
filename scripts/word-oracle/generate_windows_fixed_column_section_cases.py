import re

from generate_windows_fixed_float_flow_cases import PARAGRAPH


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


def continuous_variants():
    for kind, width in (('continuous-equal', None), ('continuous-unequal', 3360)):
        for ending in CASES:
            yield kind, width, PREFIX + ending


def generate_continuous_column_drawing_cases(output, fixtures=FIXTURES):
    for kind, width, seed in continuous_variants():
        name = seed + '-' + kind
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        original = re.search(r'<w:sectPr\b[^>]*>.*?</w:sectPr>', text)
        assert original is not None and COLS in original[0], name
        columns = COLS if width is None else uneven_columns(width)
        intro_properties = original[0].replace(COLS, '<w:cols w:space="720"/>')
        next_properties = original[0].replace(COLS, columns)
        next_properties = next_properties.replace('<w:pgSz', '<w:type w:val="continuous"/><w:pgSz', 1)
        title = (
            '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/>'
            + intro_properties + '</w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/>'
            '<w:sz w:val="22"/></w:rPr><w:t>Section title</w:t></w:r></w:p>'
        )
        text = text[:original.start()] + next_properties + text[original.end():]
        parts['word/document.xml'] = text.replace('<w:body>', '<w:body>' + title, 1).encode()
        write(output / f'{name}.docx', parts)
        yield name


def opening_variants():
    yield 'first', 'single-column-relative-anchor0', 792, 0, False
    yield 'after-two', 'single-column-relative-anchor1', 792, 2, False
    yield 'previous-title', 'single-column-relative-anchor1', 792, 1, True
    yield 'after-two-early-anchor', 'page-column-relative-anchor1', 792, 2, False
    yield 'short184-early-anchor', 'page-column-relative-anchor1', 184, 1, False


def generate_section_opening_cases(output, fixtures=FIXTURES):
    for ending, anchor, height, opening, earlier_title in opening_variants():
        seed = PREFIX + anchor + '-continuous-equal'
        name = 'word-windows-continuous-drawing-' + ending
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        title, first, *_ = re.finditer(PARAGRAPH, text)
        if opening == 0:
            text = text[:first.start()] + text[first.end():]
        elif opening == 2:
            lead = first[0].replace('sample line 1', 'lead line 0')
            text = text[:first.start()] + lead + text[first.start():]
        if earlier_title:
            lead = re.sub(r'<w:sectPr\b.*?</w:sectPr>', '', title[0]).replace('Section title', 'Previous title')
            text = text[:title.start()] + lead + text[title.start():]
        if height != 792:
            text = text.replace('w:h="15840"', f'w:h="{height * 20}"')
        parts['word/document.xml'] = text.encode()
        write(output / f'{name}.docx', parts)
        yield name


def fit_variants():
    for position in (0, 1):
        for height in (210, 216, 222, 228, 240, 260):
            if (position, height) != (1, 210):
                yield f'fit-{height}-anchor{position}', position, height


def overflow_variants():
    for height in (160, 184, 210):
        yield f'short{height}', 1, height


def generate_short_section_cases(output, variants, fixtures=FIXTURES):
    for ending, position, height in variants():
        seed = PREFIX + f'single-column-relative-anchor{position}-continuous-equal'
        name = 'word-windows-continuous-drawing-' + ending
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode().replace('w:h="15840"', f'w:h="{height * 20}"')
        parts['word/document.xml'] = text.encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_section_fit_cases(output, fixtures=FIXTURES):
    yield from generate_short_section_cases(output, fit_variants, fixtures)


def generate_section_overflow_cases(output, fixtures=FIXTURES):
    yield from generate_short_section_cases(output, overflow_variants, fixtures)


def terminal_overflow_variants():
    for ending, _, _ in overflow_variants():
        seed = 'word-windows-continuous-drawing-' + ending
        yield seed + '-terminal', seed


def generate_section_terminal_overflow_cases(output, fixtures=FIXTURES):
    for name, seed in terminal_overflow_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        _, _, _, after1, after2 = re.finditer(PARAGRAPH, text)
        parts['word/document.xml'] = (text[:after1.start()] + text[after2.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name
