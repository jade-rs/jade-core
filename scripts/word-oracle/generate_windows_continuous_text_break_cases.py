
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


def page_wrap_variants():
    for case in variants('page'):
        name, _, location = case
        if '-low-first-' in name and location != 'trailing':
            yield case


def generate_text_page_wrap_cases(output, fixtures=FIXTURES):
    yield from generate(output, 'page', page_wrap_variants(), fixtures)


def page_variant_cases(tag):
    for source, _, location in variants('page'):
        if '-low-first-' in source and (tag == 'consecutive' or location != 'trailing'):
            yield source.replace('-page-', f'-page-{tag}-'), source


def generate_page_variant_cases(output, tag, fixtures=FIXTURES):
    for name, source in page_variant_cases(tag):
        parts = read_seed(fixtures, source)
        if tag == 'consecutive':
            key = 'word/document.xml'
            marker = b'<w:br w:type="page"/>'
            assert parts[key].count(marker) == 1, name
            parts[key] = parts[key].replace(marker, marker * 2)
        else:
            key = 'word/settings.xml'
            pattern = rb'(w:name="compatibilityMode"[^>]*w:val=")15(")'
            parts[key], count = re.subn(pattern, rb'\g<1>14\2', parts[key])
            assert count == 1, name
        write(output / f'{name}.docx', parts)
        yield name


def generate_text_page_consecutive_cases(output, fixtures=FIXTURES):
    yield from generate_page_variant_cases(output, 'consecutive', fixtures)


def generate_text_page_legacy_cases(output, fixtures=FIXTURES):
    yield from generate_page_variant_cases(output, 'legacy', fixtures)


def page_then_column_variants():
    for widths, location in product(('equal', 'unequal'), ('leading', 'embedded')):
        source = f'word-windows-continuous-text-page-embedded-low-first-{widths}'
        yield f'word-windows-continuous-text-page-then-column-{location}-{widths}', source, location


def generate_text_page_then_column_cases(output, fixtures=FIXTURES):
    for name, source, location in page_then_column_variants():
        parts = read_seed(fixtures, source)
        key = 'word/document.xml'
        marker = b'<w:br w:type="page"/>'
        text = b'<w:t>On the new page</w:t>' if location == 'embedded' else b''
        assert parts[key].count(marker) == 1, name
        parts[key] = parts[key].replace(marker, marker + text + b'<w:br w:type="column"/>')
        write(output / f'{name}.docx', parts)
        yield name


def short_text_page_variants(heights, widths='equal'):
    for location, height in product(('leading', 'embedded'), heights):
        source = f'word-windows-continuous-text-page-{location}-low-first-{widths}'
        suffix = f'-{widths}' if widths != 'equal' else ''
        yield f'word-windows-continuous-text-page-short-{location}{suffix}-{height}', source, height


def generate_short_text_page(output, heights, fixtures, widths='equal'):
    yield from generate_short_text_page_variants(
        output, short_text_page_variants(heights, widths), fixtures,
    )


def generate_short_text_page_variants(output, cases, fixtures):
    for name, source, height in cases:
        parts = read_seed(fixtures, source)
        xml = parts['word/document.xml']
        assert xml.count(b'w:h="15840"') == 2, name
        parts['word/document.xml'] = xml.replace(b'w:h="15840"', f'w:h="{height * 20}"'.encode())
        write(output / f'{name}.docx', parts)
        yield name


def generate_short_text_page_controls(output, fixtures=FIXTURES):
    yield from generate_short_text_page(output, (216, 238), fixtures)


def generate_short_text_page_column_flow(output, fixtures=FIXTURES):
    yield from generate_short_text_page(output, (196, 204, 210), fixtures)


def generate_short_text_page_overflow(output, fixtures=FIXTURES):
    yield from generate_short_text_page(output, (182,), fixtures)


def generate_short_text_page_overflow_unequal(output, fixtures=FIXTURES):
    yield from generate_short_text_page(output, (182,), fixtures, widths='unequal')


def short_text_page_boundary_variants():
    for edge, widths, height in (
        ('leading', 'equal', 212),
        ('leading', 'equal', 214),
        ('embedded', 'unequal', 204),
        ('embedded', 'unequal', 216),
    ):
        source = f'word-windows-continuous-text-page-{edge}-low-first-{widths}'
        yield f'word-windows-continuous-text-page-short-{edge}-{widths}-{height}', source, height


def generate_short_text_page_boundaries(output, fixtures=FIXTURES):
    yield from generate_short_text_page_variants(output, short_text_page_boundary_variants(), fixtures)
