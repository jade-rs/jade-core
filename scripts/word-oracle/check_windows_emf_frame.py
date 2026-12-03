"""Compare printed EMF and WMF geometry with Windows Word."""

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
from generate_windows_metafile_shape_cases import PREFIX as SHAPE_PREFIX, cases as shape_cases
from generate_windows_wmf_frame_cases import PREFIX as WMF_PREFIX, cases as wmf_cases
from generate_windows_wmf_reference_cases import PREFIX as REFERENCE_PREFIX, cases as reference_cases
from windows_wmf_reference import physical_wmf_pdf_projection, screen_reference

ARCHIVE_SHA256 = 'afedd73d39522b705caee59c703ca9b44af7e10ec35bad171a170423f9645a9c'
WMF_ARCHIVE_SHA256 = 'a7ebde080c4c83fdc6de2f7daa954ebf2d10810e227effe3edb8d5570612d094'
SHAPE_ARCHIVE_SHA256 = '988b8b1bf811cb427244f99fbf0ecbfe55eb9b62cfd27ea12211286275c32d21'
REFERENCE_ARCHIVE_SHA256 = 'fe754d102ca33387ecb45605eb9ea5b0f7f7f49c67e84039ff09d539296cae0b'
COLORS = ((208, 80, 32), (32, 80, 208))
TOLERANCE_PT = .375
RASTER_SCALE = 4
MAX_ROUNDED_PAINT_DIFFERENCE = .02


def vector_boxes(page, color):
    return [tuple(item['rect']) for item in page.get_drawings()
            if item['fill'] and all(abs(255 * a - b) <= 2 for a, b in zip(item['fill'], color))]


def raster_mask(page, color, bounds, matrix=None):
    if matrix is None:
        matrix = pymupdf.Matrix(RASTER_SCALE, RASTER_SCALE)
    pixmap = page.get_pixmap(matrix=matrix, clip=bounds)
    rgb = np.frombuffer(pixmap.samples, dtype=np.uint8).reshape(pixmap.height, pixmap.width, 3)
    mask = (np.abs(rgb.astype(np.int16) - np.array(color, dtype=np.int16)) <= 4).all(axis=2)
    return mask, pixmap.x, pixmap.y


def raster_boxes(page, color, bounds, matrix=None):
    mask, offset_x, offset_y = raster_mask(page, color, bounds, matrix)
    y, x = np.nonzero(mask)
    if not len(x):
        return []
    edges = (x.min() + offset_x, y.min() + offset_y, x.max() + 1 + offset_x, y.max() + 1 + offset_y)
    return [tuple(value / RASTER_SCALE for value in edges)]


def compare_boxes(word, native, label, count):
    require(len(word) == len(native) == count, f'{label}: count differs from Word')
    for expected, actual in zip(word, native):
        require(all(abs(a - b) <= TOLERANCE_PT for a, b in zip(expected, actual)),
                f'{label}: Word {expected}, JADE {actual}')


def compare_paint(word_pdf, native_pdf, name, *, projection=None):
    with pymupdf.open(word_pdf) as word, pymupdf.open(native_pdf) as native:
        require(len(word) == len(native) == 1, f'{name}: page count changed')
        expected, actual = word[0], native[0]
        require(all(abs(a - b) <= .05 for a, b in zip(expected.rect, actual.rect)),
                f'{name}: page size changed')
        counts = (1, 1)
        if name.startswith((f'{PREFIX}empty-', f'{SHAPE_PREFIX}emf-round-rectangle-zero-',
                            f'{SHAPE_PREFIX}emf-round-rectangle-too-wide-')):
            counts = (0, 0)
        elif name.startswith(f'{SHAPE_PREFIX}emf-round-rectangle-stretched-'):
            counts = (1, 0)
        word_matrix = (projection * pymupdf.Matrix(RASTER_SCALE, RASTER_SCALE)
                       if projection is not None else None)
        for color, count in zip(COLORS, counts):
            word_boxes = vector_boxes(expected, color)
            native_boxes = vector_boxes(actual, color)
            reference_boxes = ([tuple(pymupdf.Rect(box) * projection) for box in word_boxes]
                               if projection is not None else word_boxes)
            compare_boxes(reference_boxes, native_boxes, f'{name} {color} vector', count)
            # Check the painted PDF as well as the vector path. This catches a
            # clip at the image extent when the source ink extends beyond it.
            bounds = None
            if count:
                x0, y0, x1, y1 = word_boxes[0]
                bounds = pymupdf.Rect(x0 - 1, y0 - 1, x1 + 1, y1 + 1)
            actual_bounds = bounds * projection if bounds is not None and projection is not None else bounds
            compare_boxes(raster_boxes(expected, color, bounds, word_matrix),
                          raster_boxes(actual, color, actual_bounds),
                          f'{name} {color} paint', count)
            if count and name.startswith(SHAPE_PREFIX) and 'round-rectangle' in name:
                word_mask, _, _ = raster_mask(expected, color, bounds)
                native_mask, _, _ = raster_mask(actual, color, bounds)
                different = np.count_nonzero(word_mask ^ native_mask)
                total = np.count_nonzero(word_mask | native_mask)
                require(different <= MAX_ROUNDED_PAINT_DIFFERENCE * total,
                        f'{name} {color}: {different} of {total} printed pixels differ')
    if any(name.startswith(f'{PREFIX}{case}-compat') for case in INLINE_CASES):
        compare(pdf_origins(word_pdf), pdf_origins(native_pdf), f'{name} text around EMF')


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def wmf_projection(source, page_emf, display):
    with ZipFile(source) as package:
        reference = physical_wmf_pdf_projection(package.read('word/media/image1.wmf'), page_emf, display)
    if reference is None:
        return None
    (x, y), (sx, sy) = reference
    return pymupdf.Matrix(sx, 0, 0, sy, x * (1 - sx), y * (1 - sy))


def check(output, executable, archive=None, archive_digest=ARCHIVE_SHA256, fixtures=None, *,
          case_names=None):
    archive = archive or CAPTURE_ROOT / 'emf-picture-frame' / f'word-{WORD_VERSION}.zip'
    fixtures = fixtures or ROOT / 'public/fixtures'
    require(sha256(archive.read_bytes()) == archive_digest, f'{archive}: capture changed')
    expected = (set(case_names) if case_names is not None else
                {f'{PREFIX}{name}-compat{mode}' for mode in MODES for name, *_ in cases()})
    failures = []
    reprojected = 0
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
            emf_bytes = captures.read(f'word/{page["file"]}')
            require(sha256(emf_bytes) == page['sha256'], f'{name}: Word EMF changed')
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
                projection = None
                if name.startswith((f'{SHAPE_PREFIX}wmf-headerless-', REFERENCE_PREFIX)):
                    projection = wmf_projection(source, emf_bytes, screen_reference())
                reprojected += projection is not None
                compare_paint(word_pdf, native_pdf, name, projection=projection)
            except (ValueError, subprocess.SubprocessError) as error:
                failures.append(str(error))
    require(not expected, f'Missing cases: {sorted(expected)}')
    require(not failures, '\n'.join(failures))
    print(f'{archive.parent.name}: {len(manifest["documents"])} picture frames '
          f'from Windows Word {WORD_VERSION}, {reprojected} projected to the current display')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    args = parser.parse_args()
    output = args.output_directory.resolve()
    executable = args.native_executable.resolve()
    check(output, executable)
    for group, digest, prefix, generate in (
        ('wmf-placeable-frame', WMF_ARCHIVE_SHA256, WMF_PREFIX, wmf_cases),
        ('metafile-shapes', SHAPE_ARCHIVE_SHA256, SHAPE_PREFIX, shape_cases),
        ('wmf-reference-device', REFERENCE_ARCHIVE_SHA256, REFERENCE_PREFIX, reference_cases),
    ):
        check(
            output, executable,
            archive=CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            archive_digest=digest,
            case_names={f'{prefix}{name}-compat{mode}' for mode in MODES for name, *_ in generate()},
        )
