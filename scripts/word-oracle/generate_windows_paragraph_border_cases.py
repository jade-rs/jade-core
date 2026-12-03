"""Generate isolated paragraph border cases for Windows Word."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
SEED = ROOT / 'tests/word-oracle/mac-elsa-synthetic/table-bidi-visual-mac/source.docx'
PREFIX = 'word-windows-edge-paragraph-border-'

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

if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
