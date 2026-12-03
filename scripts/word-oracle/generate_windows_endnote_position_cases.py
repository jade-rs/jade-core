"""Generate Windows Word probes for document and section endnote settings."""

from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write
from generate_windows_section_endnotes_cases import PREFIX as NOTE_PREFIX

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-endnote-position-'
CASES = (
    ('document-with-first-section-end', 'doc-end-control', ('sectEnd', None, None), False),
    ('document-with-last-section-end', 'doc-end-control', (None, None, 'sectEnd'), False),
    ('section-with-first-document-end', 'enabled', ('docEnd', None, None), False),
    ('section-with-suppressed-document-end', 'middle-suppressed', (None, 'docEnd', None), False),
    ('section-carry-to-local-document-end', 'middle-suppressed', (None, None, 'docEnd'), False),
    ('document-with-all-section-ends', 'doc-end-control', ('sectEnd', 'sectEnd', 'sectEnd'), False),
    ('default-with-local-section-ends', 'doc-end-control', ('sectEnd', 'sectEnd', 'sectEnd'), True),
)


def generate(output, fixtures=ROOT / 'public/fixtures'):
    for mode in MODES:
        for name, base, positions, omit_default in CASES:
            with ZipFile(fixtures / f'{NOTE_PREFIX}{base}-compat{mode}.docx') as source:
                parts = {entry: source.read(entry) for entry in source.namelist()}
            locations = iter(positions)

            def insert_position(match):
                position = next(locations)
                if position is None:
                    return match[0]
                return f'{match[0]}<w:endnotePr><w:pos w:val="{position}"/></w:endnotePr>'

            document, count = re.subn(r'<w:sectPr>', insert_position, parts['word/document.xml'].decode())
            if count != len(positions):
                raise ValueError(f'Expected three sections in {base}')
            parts['word/document.xml'] = document.encode()
            if omit_default:
                settings, count = re.subn(br'<w:pos w:val="docEnd"/>', b'', parts['word/settings.xml'], count=1)
                if count != 1:
                    raise ValueError(f'Expected the document endnote setting in {base}')
                parts['word/settings.xml'] = settings
            target = f'{PREFIX}{name}-compat{mode}.docx'
            write(output / target, parts)
            yield target


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
