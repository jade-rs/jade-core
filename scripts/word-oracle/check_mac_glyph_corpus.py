"""Replay the 2026-10-19 Word for Mac corpus with the installed Office fonts."""

import argparse
import csv
import hashlib
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from check_mac_character_effects import compare_character_effects
from check_platform_coordinates import ROOT, checked_file, compare, pdf_origins, read_json, require


CORPUS = 'tests/word-oracle/mac-glyph-corpus-20261019'
SOURCE_REVISION = '6a223d56f16f1e1deb8e4555565b49dd5d1739ef'
MANIFEST_SIZE = 118
EMPTY_REFERENCES = {'blank', 'table-lacked', 'table-nested-double', 'table-nested-single'}
ARCHIVED_REFERENCE = {
    'noto-jp-yokohama_page6': 'PDF extraction emits CJK radicals for ideographs',
    'system-dev-contract': 'PDF extraction emits CJK radicals for ideographs',
    'table-row-height-overflow': 'PDF extraction includes 50 additional glyphs',
    'tabs': 'PDF extraction emits a CJK radical for an ideograph',
    'toc': 'PDF extraction emits CJK radicals for ideographs',
}
# The third column extends past the page edge. The PDF paint trace includes
# those literal characters and origins without expanding or moving the page.
PDF_PAINT_TRACE = {'yokohama_table'}
ARABIC_TABLE_FIXTURE = 'table-object-edge-cases'
CHARACTER_EFFECTS_FIXTURE = 'char-effects'
PDF_EXPORT_FIXTURES = {ARABIC_TABLE_FIXTURE, CHARACTER_EFFECTS_FIXTURE}
# The source word مرحبا is stored as base letters in the DOCX. Word's PDF
# maps four of its shaped glyphs to these single-letter presentation forms.
WORD_ARABIC_TABLE_FORMS = str.maketrans({
    '\ufee3': '\u0645',
    '\ufea3': '\u062d',
    '\ufe91': '\u0628',
    '\ufe8e': '\u0627',
})
# Keep both comparisons visible while these cases are investigated in #222.
PENDING = {
    'math': 'PDF character mapping and equation layout need separate checks',
    'toc-tc-field-edge-cases': 'Empty simple TC fields reorder visible text in Word',
    'unicode-segmentation': 'Word paints a joined family emoji and reports different Unicode text units',
}


def manifest():
    with (ROOT / CORPUS / 'SHA256.tsv').open(encoding='utf-8', newline='') as stream:
        rows = list(csv.DictReader(stream, delimiter='\t'))
    names = {row['fixture'] for row in rows}
    require(len(rows) == len(names) == MANIFEST_SIZE, 'Unexpected corpus size or duplicate fixture')
    require(EMPTY_REFERENCES | ARCHIVED_REFERENCE.keys() | PDF_PAINT_TRACE
            | PDF_EXPORT_FIXTURES | PENDING.keys() <= names,
            'Unknown fixture in corpus exceptions')
    require(all(Path(name).name == name and name not in ('', '.', '..') for name in names),
            'Invalid fixture name')
    return rows


def fixture_source(name, digest, output):
    relative = f'public/fixtures/{name}.docx'
    current = ROOT / relative
    if current.is_file() and hashlib.sha256(current.read_bytes()).hexdigest() == digest:
        return current
    data = subprocess.check_output(['git', 'show', f'{SOURCE_REVISION}:{relative}'], cwd=ROOT)
    require(hashlib.sha256(data).hexdigest() == digest, f'{name}: original input hash changed')
    source = output / f'{name}.docx'
    source.write_bytes(data)
    return source


def archived_reference(path, row):
    raw = read_json(path)
    for field in ('docx_sha256', 'pdf_sha256'):
        require(raw[field] == row[field], f'{row["fixture"]}: archived {field} changed')
    require((raw['word_version'], raw['word_build']) == ('16.114', '16.114.26101123'),
            f'{row["fixture"]}: unexpected Word build')
    return {
        'page_count': raw['page_count'],
        'glyphs': [
            [page['page'], glyph['text'], glyph['x_pt'],
             glyph.get('baseline_pt', line['baseline_pt'])]
            for page in raw['pages'] for line in page['rows'] for glyph in line['characters']
        ],
    }


def pdf_paint_origins(path):
    import pymupdf

    with pymupdf.open(path) as document:
        return {
            'page_count': len(document),
            'glyphs': [[number, chr(char[0]), *char[2]]
                       for number, page in enumerate(document, 1)
                       for span in page.get_texttrace() for char in span['chars']],
        }


def arabic_table_reference(layout):
    return {
        **layout,
        'glyphs': [[page, text.translate(WORD_ARABIC_TABLE_FORMS), x, y]
                   for page, text, x, y in layout['glyphs']],
    }


def compare_capture(name, expected, actual):
    word_glyphs = sum(not glyph[1].isspace() for glyph in expected['glyphs'])
    jade_glyphs = sum(not glyph[1].isspace() for glyph in actual['glyphs'])
    error = None
    try:
        if name in EMPTY_REFERENCES:
            require(word_glyphs == jade_glyphs == 0, f'{name}: expected a text-free capture')
            require(actual['page_count'] == expected['page_count'], f'{name}: page count')
        else:
            compare(expected, actual, name)
    except (ValueError, OverflowError) as exception:
        error = str(exception)
    return {'word_glyphs': word_glyphs, 'jade_glyphs': jade_glyphs, 'error': error}


def replay_captures(row, executable, output, result):
    name = row['fixture']
    archived = checked_file(ROOT, {'file': f'{CORPUS}/{name}.json', 'sha256': row['json_sha256']})
    pdf = checked_file(ROOT, {'file': f'{CORPUS}/pdf/{name}.pdf', 'sha256': row['pdf_sha256']})
    source = fixture_source(name, row['docx_sha256'], output)
    raw = pdf_paint_origins(pdf) if name in PDF_PAINT_TRACE else pdf_origins(pdf, unclipped=True)
    reference = archived_reference(archived, row)
    result['pages'] = raw['page_count']
    capture = output / f'{name}.json'
    command = [executable, source, capture, 'mac']
    if name == ARABIC_TABLE_FIXTURE:
        raw = arabic_table_reference(raw)
        reference = arabic_table_reference(reference)
    if name in PDF_EXPORT_FIXTURES:
        exported = output / f'{name}-jade.pdf'
        command.append(exported)
    subprocess.run(command + ['--final-view', '--without-formatting-marks',
                              '--without-page-image'], check=True, timeout=180)
    actual = read_json(capture)
    require(actual['input_sha256'] == actual['render_input_sha256'] == row['docx_sha256'],
            f'{name}: rendered source hash changed')
    # U+FFFC is the layout engine's inline object placeholder.
    actual['glyphs'] = [glyph for glyph in actual['glyphs'] if glyph[1] != '\ufffc']
    result['pdf'] = compare_capture(name, raw, actual)
    result['archive'] = compare_capture(name, reference, actual)
    if name == ARABIC_TABLE_FIXTURE:
        result['pdf_export'] = compare_capture(name, raw, pdf_origins(exported, unclipped=True))
    elif name == CHARACTER_EFFECTS_FIXTURE:
        result['paint'] = {'error': None, **compare_character_effects(pdf, exported, actual)}
    require(raw['page_count'] == reference['page_count'] == actual['page_count'],
            f'Page count changed: PDF {raw["page_count"]}, archive {reference["page_count"]}, '
            f'Jade {actual["page_count"]}')
    if name not in EMPTY_REFERENCES:
        require(all(any(not glyph[1].isspace() for glyph in layout['glyphs'])
                    for layout in (raw, reference, actual)), 'Empty text capture')


def replay(row, executable, output):
    name = row['fixture']
    if name == CHARACTER_EFFECTS_FIXTURE:
        selected = 'paint'
    else:
        selected = 'archive' if name in ARCHIVED_REFERENCE else 'pdf'
    result = {
        'fixture': name,
        'pages': None,
        'gate': 'pending' if name in PENDING else selected,
        'reason': PENDING.get(name) or ARCHIVED_REFERENCE.get(name),
        'pdf_method': 'paint-trace' if name in PDF_PAINT_TRACE else 'rawdict',
        'pdf': None,
        'archive': None,
        'passed': False,
    }
    try:
        replay_captures(row, executable, output, result)
    except (OSError, ValueError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as error:
        result['replay_error'] = str(error)
    else:
        result['passed'] = result[selected]['error'] is None
        if 'pdf_export' in result:
            result['passed'] &= result['pdf_export']['error'] is None
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('executable', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    require(sys.platform == 'darwin', 'The corpus needs macOS and its installed Word fonts')
    executable = args.executable.resolve(strict=True)
    args.output.mkdir(parents=True, exist_ok=False)
    rows = manifest()
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda row: replay(row, executable, args.output), rows))
    report = args.output / 'report.json'
    report.write_text(json.dumps(results, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    for row in results:
        if 'replay_error' in row:
            state = 'error'
            print(f'{row["fixture"]}: {row["replay_error"]}', file=sys.stderr)
        else:
            state = 'pass' if row['passed'] else 'diff'
        print(f'{row["fixture"]}\t{row["pages"]}\t{row["gate"]}\t{state}')
    failures = [row['fixture'] for row in results
                if 'replay_error' in row or (row['gate'] != 'pending' and not row['passed'])]
    print(f'{len(results)} fixtures, {len(failures)} gate failures, {len(PENDING)} pending')
    if failures:
        print(f'Failed fixtures: {", ".join(failures)}', file=sys.stderr)
    return bool(failures)


if __name__ == '__main__':
    sys.exit(main())
