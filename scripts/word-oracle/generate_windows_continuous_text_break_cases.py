
from itertools import product
import re

from generate_windows_fixed_float_flow_cases import PARAGRAPH
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def variants(kind):
    for location, order, widths in product(
        ('leading', 'embedded', 'trailing'), ('low-first', 'high-first'), ('equal', 'unequal')
    ):
        name = f'word-windows-continuous-text-{kind}-{location}-{order}-{widths}'
        seed = f'word-windows-continuous-picture-pair-between-{kind}-break-{order}-{widths}'
        yield name, seed, location


def generate(output, kind, cases, fixtures=FIXTURES):
    for name, seed, location in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        _, _, bridge, *_ = re.finditer(PARAGRAPH, xml)
        before = '<w:t>Before the break</w:t>' if location != 'leading' else ''
        after = '<w:t>After the break</w:t>' if location != 'trailing' else ''
        marker = f'<w:br w:type="{kind}"/>'
        assert bridge[0].count(marker) == 1, name
        styled = '<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr>'
        changed = bridge[0].replace('<w:r>'+marker, '<w:r>'+styled+before+marker+after, 1)
        assert changed != bridge[0], name
        parts['word/document.xml'] = (xml[:bridge.start()]+changed+xml[bridge.end():]).encode()
        write(output/f'{name}.docx',parts)
        yield name


def page_control_variants():
    for case in variants('page'):
        name, _, location = case
        if '-high-first-' in name or location == 'trailing':
            yield case


def generate_text_page_control_cases(output, fixtures=FIXTURES):
    yield from generate(output, 'page', page_control_variants(), fixtures)


def generate_text_column_cases(output, fixtures=FIXTURES):
    yield from generate(output, 'column', variants('column'), fixtures)


def short_text_column_variants():
    for height in (210, 216, 234, 250):
        yield f'word-windows-continuous-text-column-short-{height}', height


def generate_short_text_column_cases(output, fixtures=FIXTURES):
    for name, height in short_text_column_variants():
        parts = read_seed(fixtures, 'word-windows-continuous-text-column-leading-low-first-equal')
        text = parts['word/document.xml'].decode()
        assert text.count('w:h="15840"') == 2, name
        parts['word/document.xml'] = text.replace('w:h="15840"', f'w:h="{height * 20}"').encode()
        write(output / f'{name}.docx', parts)
        yield name
