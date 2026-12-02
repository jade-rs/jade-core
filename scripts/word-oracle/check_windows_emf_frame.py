"""Compare printed EMF and placeable WMF geometry with Windows Word."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from zipfile import ZipFile

import numpy as np
import pymupdf

from check_platform_coordinates import ROOT, compare, pdf_origins, require
from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION
from generate_windows_emf_frame_cases import INLINE_CASES, MODES, PREFIX, cases
from generate_windows_wmf_frame_cases import PREFIX as WMF_PREFIX, cases as wmf_cases

ARCHIVE_SHA256 = 'afedd73d39522b705caee59c703ca9b44af7e10ec35bad171a170423f9645a9c'
WMF_ARCHIVE_SHA256 = 'a7ebde080c4c83fdc6de2f7daa954ebf2d10810e227effe3edb8d5570612d094'
COLORS = ((208, 80, 32), (32, 80, 208))
TOLERANCE_PT = .375
RASTER_SCALE = 4


def vector_boxes(page, color):
    return [tuple(item['rect']) for item in page.get_drawings()
            if item['fill'] and all(abs(255 * a - b) <= 2 for a, b in zip(item['fill'], color))]


def raster_boxes(page, color, bounds):
    pixmap = page.get_pixmap(matrix=pymupdf.Matrix(RASTER_SCALE, RASTER_SCALE), clip=bounds)
    rgb = np.frombuffer(pixmap.samples, dtype=np.uint8).reshape(pixmap.height, pixmap.width, 3)
    mask = (np.abs(rgb.astype(np.int16) - np.array(color, dtype=np.int16)) <= 4).all(axis=2)
    y, x = np.nonzero(mask)
    if not len(x):
        return []
    edges = (x.min() + pixmap.x, y.min() + pixmap.y, x.max() + 1 + pixmap.x, y.max() + 1 + pixmap.y)
    return [tuple(value / RASTER_SCALE for value in edges)]


def compare_boxes(word, native, label, count):
    require(len(word) == len(native) == count, f'{label}: count differs from Word')
    for expected, actual in zip(word, native):
        require(all(abs(a - b) <= TOLERANCE_PT for a, b in zip(expected, actual)),
                f'{label}: Word {expected}, JADE {actual}')


def compare_paint(word_pdf, native_pdf, name):
    with pymupdf.open(word_pdf) as word, pymupdf.open(native_pdf) as native:
        require(len(word) == len(native) == 1, f'{name}: page count changed')
        expected, actual = word[0], native[0]
        require(all(abs(a - b) <= .05 for a, b in zip(expected.rect, actual.rect)),
                f'{name}: page size changed')
        count = 0 if name.startswith(f'{PREFIX}empty-') else 1
        for color in COLORS:
            word_boxes = vector_boxes(expected, color)
            native_boxes = vector_boxes(actual, color)
            compare_boxes(word_boxes, native_boxes, f'{name} {color} vector', count)
            # Check the painted PDF as well as the vector path. This catches a
            # clip at the image extent when the source ink extends beyond it.
            bounds = None
            if count:
                x0, y0, x1, y1 = word_boxes[0]
                bounds = pymupdf.Rect(x0 - 1, y0 - 1, x1 + 1, y1 + 1)
            compare_boxes(raster_boxes(expected, color, bounds), raster_boxes(actual, color, bounds),
                          f'{name} {color} paint', count)
    if any(name.startswith(f'{PREFIX}{case}-compat') for case in INLINE_CASES):
        compare(pdf_origins(word_pdf), pdf_origins(native_pdf), f'{name} text around EMF')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def check(output, executable, archive=None, archive_digest=ARCHIVE_SHA256, fixtures=None, *,
          case_names=None):
    archive = archive or CAPTURE_ROOT / 'emf-picture-frame' / f'word-{WORD_VERSION}.zip'
    fixtures = fixtures or ROOT / 'public/fixtures'
    require(sha256(archive.read_bytes()) == archive_digest, f'{archive}: capture changed')
    expected = (set(case_names) if case_names is not None else
                {f'{PREFIX}{name}-compat{mode}' for mode in MODES for name, *_ in cases()})
    failures = []
    with ZipFile(archive) as captures:
        manifest = json.loads(captures.read('word/capture.json').decode('utf-8-sig'))
        require(manifest['product_version'] == WORD_VERSION, 'Incorrect Word version')
        for captured in manifest['documents']:
            name = captured['name']
            require(name in expected, f'{name}: unknown or duplicate fixture')
            expected.remove(name)
            source = fixtures / f'{name}.docx'
            source_digest = captured['input_sha256']
            require(sha256(source.read_bytes()) == source_digest, f'{name}: DOCX changed')
            pdf_bytes = captures.read(f'word/{name}.pdf')
            require(sha256(pdf_bytes) == captured['pdf_sha256'], f'{name}: Word PDF changed')
            require(len(captured['metafiles']) == captured['page_count'] == 1,
                    f'{name}: expected a single Word page')
            page, = captured['metafiles']
            require(sha256(captures.read(f'word/{page["file"]}')) == page['sha256'],
                    f'{name}: Word EMF changed')
            case = output / name
            case.mkdir(parents=True, exist_ok=True)
            word_pdf, native_pdf, snapshot = case / 'word.pdf', case / 'native.pdf', case / 'native.json'
            word_pdf.write_bytes(pdf_bytes)
            try:
                subprocess.run([str(executable), str(source), str(snapshot), 'windows', str(native_pdf),
                                '--without-formatting-marks', '--without-page-image'],
                               check=True, timeout=60)
                require(json.loads(snapshot.read_bytes())['input_sha256'] == source_digest,
                        f'{name}: JADE rendered different input')
                require(native_pdf.read_bytes() != pdf_bytes, f'{name}: Word self-comparison')
                compare_paint(word_pdf, native_pdf, name)
            except (ValueError, subprocess.SubprocessError) as error:
                failures.append(str(error))
    require(not expected, f'Missing cases: {sorted(expected)}')
    require(not failures, '\n'.join(failures))
    print(f'{archive.parent.name}: {len(manifest["documents"])} picture frames '
          f'from Windows Word {WORD_VERSION}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    args = parser.parse_args()
    output = args.output_directory.resolve()
    executable = args.native_executable.resolve()
    check(output, executable)
    check(
        output, executable,
        archive=CAPTURE_ROOT / 'wmf-placeable-frame' / f'word-{WORD_VERSION}.zip',
        archive_digest=WMF_ARCHIVE_SHA256,
        case_names={f'{WMF_PREFIX}{name}-compat{mode}' for mode in MODES for name, *_ in wmf_cases()},
    )
