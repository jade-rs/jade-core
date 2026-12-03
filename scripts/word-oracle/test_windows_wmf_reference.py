"""Check device projection against archived Word and hosted renderer coordinates."""

import unittest
from zipfile import ZipFile

import pymupdf

from check_windows_emf_frame import (
    CAPTURE_ROOT, COLORS, ROOT, SHAPE_PREFIX, WORD_VERSION, compare_boxes,
    vector_boxes, wmf_projection,
)
from generate_windows_wmf_reference_cases import PREFIX
from windows_wmf_reference import word_picture_reference

DIFFERENT_DISPLAY = (1024, 768, 271, 203)


def picture(group, name):
    with ZipFile(CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip') as capture:
        return (ROOT / 'public/fixtures' / f'{name}.docx',
                capture.read(f'word/{name}-1.emf'), capture.read(f'word/{name}.pdf'))


class WmfReferenceDeviceTest(unittest.TestCase):
    def test_original_device_keeps_absolute_word_reference(self):
        source, emf, _ = picture('metafile-shapes', f'{SHAPE_PREFIX}wmf-headerless-wide-rectangle-compat15')
        display, _ = word_picture_reference(emf)
        self.assertIsNone(wmf_projection(source, emf, display))

    def test_other_device_keeps_word_anchor_and_rejects_displacement(self):
        name = f'{SHAPE_PREFIX}wmf-headerless-wide-rectangle-compat15'
        source, emf, pdf = picture('metafile-shapes', name)
        projection = wmf_projection(source, emf, DIFFERENT_DISPLAY)
        with pymupdf.open(stream=pdf) as word:
            original, = vector_boxes(word[0], COLORS[0])
        # The unchanged renderer geometry recorded by the hosted Windows job.
        hosted = (94.050003, 116.018501, 149.407501, 164.255508)
        with self.assertRaises(ValueError):
            compare_boxes([original], [hosted], name, 1)
        projected = tuple(pymupdf.Rect(original) * projection)
        compare_boxes([projected], [hosted], name, 1)
        displaced = tuple(value + .75 if i % 2 else value for i, value in enumerate(hosted))
        with self.assertRaises(ValueError):
            compare_boxes([projected], [displaced], name, 1)

    def test_threshold_fixtures_cover_physical_and_logical_windows(self):
        for axis in ('height', 'width'):
            with self.subTest(axis=axis):
                logical = picture('wmf-reference-device', f'{PREFIX}{axis}-20-compat15')
                physical = picture('wmf-reference-device', f'{PREFIX}{axis}-21-compat15')
                self.assertIsNone(wmf_projection(*logical[:2], DIFFERENT_DISPLAY))
                self.assertIsNotNone(wmf_projection(*physical[:2], DIFFERENT_DISPLAY))


if __name__ == '__main__':
    unittest.main()
