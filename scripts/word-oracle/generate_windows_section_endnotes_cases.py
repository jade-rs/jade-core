"""Generate Windows Word controls for section endnote placement and numbering."""

from pathlib import Path
from zipfile import ZipFile
import re

from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write
from generate_windows_textbox_autofit_cases import run

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-section-endnotes-'
CASES = (
    ('middle-suppressed', 'nextPage', 2, 'sectEnd', 'continuous', ()),
    ('last-suppressed', 'nextPage', 4, 'sectEnd', 'continuous', ()),
    ('middle-last-suppressed', 'nextPage', 6, 'sectEnd', 'continuous', ()),
    ('enabled', 'nextPage', 0, 'sectEnd', 'continuous', ()),
    ('middle-continuous', 'continuous', 2, 'sectEnd', 'continuous', ()),
    ('middle-restarts', 'nextPage', 2, 'sectEnd', 'eachSect', ()),
    ('doc-end-control', 'nextPage', 2, 'docEnd', 'continuous', ()),
    ('local-restarts', 'nextPage', 2, 'sectEnd', 'eachSect', (0, 1, 2)),
    ('first-local-restart', 'nextPage', 2, 'sectEnd', 'eachSect', (0,)),
    ('last-local-restart', 'nextPage', 2, 'sectEnd', 'eachSect', (2,)),
    ('local-decimal', 'nextPage', 2, 'sectEnd', 'continuous', (0, 1, 2)),
)
START_CASES = {'middle-suppressed', 'local-decimal', 'local-restarts',
               'first-local-restart', 'last-local-restart'}


def cases():
    for case in CASES:
        yield (*case, False)
        if case[0] in START_CASES:
            yield (f'{case[0]}-start', *case[1:], True)


def generate(fixtures, seed=ROOT / 'public/fixtures/endnote.docx'):
    with ZipFile(seed) as archive:
        original = {name: archive.read(name) for name in archive.namelist()}
    document = original['word/document.xml'].decode()
    notes = original['word/endnotes.xml'].decode()
    template = re.search(r'<w:endnote w:id="1">.*?</w:endnote>', notes, re.S)
    if template is None:
        raise ValueError('Missing note template in endnote.docx')
    mark_style = '<w:rPr><w:rStyle w:val="ac"/></w:rPr>'
    page = ('<w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" '
            'w:header="720" w:footer="720" w:gutter="0"/>')
    letters = ('Alpha', 'Bravo', 'Charlie')
    new_notes = ''.join(
        f'<w:endnote w:id="{i+1}"><w:p><w:pPr><w:pStyle w:val="aa"/></w:pPr>'
        f'<w:r>{mark_style}<w:endnoteRef/></w:r>{run(" Note " + name)}</w:p></w:endnote>'
        for i, name in enumerate(letters)
    )
    mode_tag = r'(<w:compatSetting[^>]*w:name="compatibilityMode"[^>]*w:val=")\d+(")'
    for mode in MODES:
        settings, count = re.subn(mode_tag, lambda m: f'{m[1]}{mode}{m[2]}', original['word/settings.xml'].decode())
        if count != 1:
            raise ValueError('Expected the mode in endnote.docx')
        for name, break_kind, suppressed, position, restart, sections_with_numbering, start in cases():
            def section(index):
                numbering = ''
                if index in sections_with_numbering:
                    start_tag = '<w:numStart w:val="7"/>' if start else ''
                    numbering = ('<w:endnotePr><w:numFmt w:val="decimal"/>'
                                 f'{start_tag}'
                                 f'<w:numRestart w:val="{restart}"/></w:endnotePr>')
                flag = '<w:noEndnote/>' if suppressed & (1 << index) else ''
                return f'<w:sectPr>{numbering}<w:type w:val="{break_kind}"/>{page}{flag}</w:sectPr>'

            body = ''
            for index, letter in enumerate(letters):
                body += (f'<w:p>{run("Section " + letter)}<w:r>{mark_style}'
                         f'<w:endnoteReference w:id="{index+1}"/></w:r></w:p>'
                         f'<w:p>{run("End " + letter)}</w:p>')
                if index == len(letters) - 1:
                    body += section(index)
                else:
                    body += f'<w:p><w:pPr>{section(index)}</w:pPr></w:p>'
            updated, count = re.subn(r'<w:body>.*?</w:body>', lambda _: f'<w:body>{body}</w:body>',
                                    document, flags=re.S)
            if count != 1:
                raise ValueError('Expected one body in endnote.docx')
            parts = dict(original)
            start_tag = '<w:numStart w:val="9"/>' if start else ''
            props = (f'<w:endnotePr><w:pos w:val="{position}"/>'
                     f'<w:numFmt w:val="decimal"/>{start_tag}<w:numRestart w:val="{restart}"/>')
            parts['word/settings.xml'] = settings.replace('<w:endnotePr>', props, 1).encode()
            parts['word/document.xml'] = updated.encode()
            parts['word/endnotes.xml'] = notes.replace(template[0], new_notes).encode()
            target = f'{PREFIX}{name}-compat{mode}.docx'
            write(fixtures / target, parts)
            yield target


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
