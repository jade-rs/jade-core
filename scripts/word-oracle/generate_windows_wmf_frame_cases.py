"""Generate placeable WMF pictures with independent frame and DOCX extents."""

from functools import reduce
from operator import xor
import struct

from generate_windows_emf_frame_cases import ROOT, generate, wmf_record

PREFIX = 'word-windows-edge-wmf-placeable-'
SHAPES = ('rectangle', 'ellipse', 'polygon')
FRAMES = (
    ('wide', (1440, 720), (90, 126)),
    ('tall', (720, 1440), (150, 70)),
    ('square', (1080, 1080), (144, 72)),
)


def metafile(width, height, units, shape):
    def draw(x0, y0, x1, y1):
        left, top, right, bottom = (
            round(percent / 100 * extent)
            for percent, extent in zip((x0, y0, x1, y1), (width, height, width, height))
        )
        if shape == 'polygon':
            return wmf_record(0x324, 4, left, top, right, top + (bottom - top) // 4,
                              right - (right - left) // 3, bottom, left, bottom - (bottom - top) // 4)
        if shape == 'round-rectangle':
            return wmf_record(0x61c, (bottom - top) // 3, (right - left) // 4, bottom, right, top, left)
        return wmf_record(0x418 if shape == 'ellipse' else 0x41b, bottom, right, top, left)

    records = (
        wmf_record(0x103, 8),  # MM_ANISOTROPIC
        wmf_record(0x20b, 0, 0),
        wmf_record(0x20c, height, width),
        wmf_record(0x2fa, 5, 1, 0, 0, 0),  # Null pen.
        wmf_record(0x12d, 0),
        wmf_record(0x2fc, 0, 0x50d0, 0x20, 0),
        wmf_record(0x12d, 1),
        draw(10, 14, 72, 53),
        wmf_record(0x2fc, 0, 0xffff, 0xff, 0),
        wmf_record(0x12d, 2),
        wmf_record(0x1f0, 1),
        wmf_record(0x2fc, 0, 0x5020, 0xd0, 0),
        wmf_record(0x12d, 1),
        draw(45, 59, 90, 84),
        wmf_record(0x12d, 2),
        wmf_record(0x1f0, 1),
        wmf_record(0),
    )
    file_words = 9 + sum(len(record) // 2 for record in records)
    raw = struct.pack('<HHHIHIH', 1, 9, 0x300, file_words, 3,
                      max(map(len, records)) // 2, 0) + b''.join(records)
    header = struct.pack('<IH4hHI', 0x9ac6cdd7, 0, 0, 0, width, height, units, 0)
    return header + struct.pack('<H', reduce(xor, struct.unpack('<10H', header))) + raw


def cases():
    for frame, (width, height), output in FRAMES:
        for shape in SHAPES:
            yield f'{frame}-physical-{shape}', output, 'wmf', metafile(width, height, 96, shape)
            # Smaller output extents reduce display-device rounding while
            # still exercising the default WMF units.
            smaller_output = tuple(extent // 2 for extent in output)
            yield (f'{frame}-default-units-{shape}', smaller_output, 'wmf',
                   metafile(5 * width, 5 * height, 60000, shape))
    for shape in SHAPES:
        yield f'logical-window-{shape}', (120, 72), 'wmf', metafile(144, 72, 60000, shape)


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures', picture_cases=cases, prefix=PREFIX):
        print(name)
