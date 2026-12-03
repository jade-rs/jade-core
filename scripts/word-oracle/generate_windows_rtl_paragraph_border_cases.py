"""Generate logical alignment and indentation pairs for Windows RTL paragraphs."""
from itertools import product
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-rtl-paragraph-outline-'
SEED = ROOT / 'public/fixtures/word-windows-edge-paragraph-border-box-indent-size8-space4.docx'


def variants():
    for version, alignment, indent in product((12, 15), ('left', 'right', 'start', 'end'), ('legacy', 'logical')):
        yield f'{PREFIX}{alignment}-{indent}-compat{version}', version, alignment, indent


def generate(output, source=SEED):
    with ZipFile(source) as archive:
        original = {name: archive.read(name) for name in archive.namelist()}
    spacing = b'<w:spacing'
    ind = b'<w:ind w:left="720" w:right="360" w:hanging="120"/>'
    for name, version, alignment, indent in variants():
        parts = dict(original)
        xml = parts['word/document.xml']
        if xml.count(ind) != 1 or xml.count(spacing) != 1:
            raise ValueError('Expected one spaced and indented paragraph')
        values = ind if indent == 'legacy' else ind.replace(b'w:left', b'w:start').replace(b'w:right', b'w:end')
        jc = f'<w:jc w:val="{alignment}"/>'.encode()
        parts['word/document.xml'] = xml.replace(spacing, b'<w:bidi/>' + spacing).replace(ind, values + jc)
        settings, count = re.subn(rb'(<w:compatSetting w:name="compatibilityMode"[^>]*\bw:val=")\d+',
                                  lambda match: match[1] + str(version).encode(), parts['word/settings.xml'])
        if count != 1:
            raise ValueError('Expected one compatibility mode setting')
        parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name

if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
