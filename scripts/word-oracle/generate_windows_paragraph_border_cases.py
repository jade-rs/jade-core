"""Generate isolated paragraph border cases for Windows Word."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
SEED = ROOT / 'tests/word-oracle/mac-elsa-synthetic/table-bidi-visual-mac/source.docx'
PREFIX = 'word-windows-edge-paragraph-border-'
CONTINUATION_SEEDS = (
    'word-windows-edge-paragraph-border-box-flush-size4-space0',
    'word-windows-edge-paragraph-border-box-indent-size4-space4',
    'word-windows-edge-paragraph-border-box-flush-size16-space4',
    'word-windows-edge-paragraph-border-box-indent-size8-space4',
    'word-windows-edge-rtl-paragraph-outline-left-legacy-compat15',
    'word-windows-edge-rtl-paragraph-outline-end-logical-compat15',
)

def variants():
    for side, indent, width, space in product(('top', 'bottom', 'box'), ('flush', 'indent'), (4, 8, 16), (0, 4)):
        yield f'{PREFIX}{side}-{indent}-size{width}-space{space}', side, indent, width, space

def generate(output, source=SEED):
    with ZipFile(source) as archive:
        parts = {name: archive.read(name) for name in archive.namelist()}
    xml = parts['word/document.xml'].decode()
    lead, sep, body = xml.partition('<w:body>')
    if not sep:
        raise ValueError('Expected document body')
    section = re.search(r'<w:sectPr\b[^>]*>.*?</w:sectPr>', body, re.DOTALL)
    if not section:
        raise ValueError('Expected section properties')
    def paragraph(label, properties=''):
        return (f'<w:p><w:pPr>{properties}</w:pPr><w:r><w:rPr>'
                f'<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/>'
                f'</w:rPr><w:t>{label}</w:t></w:r></w:p>')
    for name, side, indent, width, space in variants():
        rules = ''.join(f'<w:{edge} w:val="single" w:sz="{width}" w:space="{space}" w:color="4F81BD"/>'
                        for edge in (('top', 'left', 'bottom', 'right') if side == 'box' else (side,)))
        ppr = f'<w:pBdr>{rules}</w:pBdr><w:spacing w:before="160" w:after="200"/>'
        if indent == 'indent':
            ppr += '<w:ind w:left="720" w:right="360" w:hanging="120"/>'
        payload = (paragraph('Reference before') + paragraph('Bordered paragraph', ppr)
                   + paragraph('Reference after') + section[0])
        output_parts = dict(parts)
        output_parts['word/document.xml'] = (lead + sep + payload + '</w:body></w:document>').encode()
        write(output / f'{name}.docx', output_parts)
        yield name


def continuation_names():
    return [f'{name}-continuation' for name in CONTINUATION_SEEDS]


def generate_continuations(output, sources=ROOT / 'public/fixtures'):
    for seed, name in zip(CONTINUATION_SEEDS, continuation_names(), strict=True):
        with ZipFile(sources / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml']
        text = b'<w:t>Bordered paragraph</w:t>'
        if xml.count(text) != 1:
            raise ValueError(f'Expected one bordered paragraph in {seed}')
        parts['word/document.xml'] = xml.replace(text, text + b'<w:br/><w:t>Continued paragraph</w:t>')
        write(output / f'{name}.docx', parts)
        yield name


def double_variants(widths=(8, 16), indents=('flush', 'indent')):
    for side, indent, width, space in product(('top', 'bottom', 'box'), indents, widths, (0, 4)):
        name = f'{PREFIX}{side}-{indent}-size{width}-space{space}'
        yield name, name.replace(PREFIX, 'word-windows-edge-paragraph-double-borders-', 1)


def generate_double_borders(output, sources=ROOT / 'public/fixtures', *, widths=(8, 16), indents=('flush', 'indent')):
    for seed, name in double_variants(widths, indents):
        with ZipFile(sources / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pBdr>)(.*?)(</w:pBdr>)',
                             lambda m: m[1] + m[2].replace('w:val="single"', 'w:val="double"') + m[3], xml)
        if count != 1:
            raise ValueError(f'Expected one paragraph border in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def group_variants():
    for separator, indent, width, space in product(('none', 'between'), ('flush', 'indent'), (4, 8), (0, 4)):
        seed = f'{PREFIX}box-{indent}-size{width}-space{space}'
        name = f'word-windows-edge-paragraph-border-groups-{separator}-{indent}-size{width}-space{space}'
        yield seed, name, separator, width, space


def generate_border_groups(output, sources=ROOT / 'public/fixtures'):
    for seed, name, separator, width, space in group_variants():
        with ZipFile(sources / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        bordered = r'<w:p><w:pPr><w:pBdr>.*?<w:t>Bordered paragraph</w:t></w:r></w:p>'

        def group_paragraphs(match):
            first = match[0]
            if separator == 'between':
                edge = f'<w:between w:val="single" w:sz="{width}" w:space="{space}" w:color="4F81BD"/>'
                first = first.replace('</w:pBdr>', edge + '</w:pBdr>')
            return ''.join(first.replace('Bordered paragraph', label) for label in (
                'Bordered paragraph', 'Second paragraph', 'Third paragraph',
            ))

        xml, count = re.subn(bordered, group_paragraphs, xml)
        if count != 1:
            raise ValueError(f'Expected one paragraph border in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def group_spacing_variants():
    for separator, (before, after) in product(('none', 'between'), ((0, 200), (240, 0), (240, 100), (0, 0))):
        seed = f'word-windows-edge-paragraph-border-groups-{separator}-flush-size8-space4'
        yield seed, f'{seed}-before{before}-after{after}', before, after


def generate_group_spacing(output, sources=ROOT / 'public/fixtures'):
    original = b'<w:spacing w:before="160" w:after="200"/>'
    for seed, name, before, after in group_spacing_variants():
        with ZipFile(sources / f'{seed}.docx') as archive:
            parts = {part: archive.read(part) for part in archive.namelist()}
        xml = parts['word/document.xml']
        if xml.count(original) != 3:
            raise ValueError(f'Expected three bordered paragraphs in {seed}')
        spacing = f'<w:spacing w:before="{before}" w:after="{after}"/>'.encode()
        parts['word/document.xml'] = xml.replace(original, spacing)
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    output = ROOT / 'public/fixtures'
    for group in (generate, generate_continuations, generate_double_borders, generate_border_groups, generate_group_spacing):
        for name in group(output):
            print(name)
    for name in generate_double_borders(output, widths=(4,), indents=('indent',)):
        print(name)
