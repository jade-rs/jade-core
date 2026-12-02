"""Generate Word controls for printed EMF frames and reference devices."""

from pathlib import Path
import re
import struct
from zipfile import ZipFile

from generate_windows_page_break_cases import MODES
from generate_windows_script_cases import write
from generate_windows_textbox_autofit_cases import run

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-emf-frame-'
CASES = (
    ('standard', (0, 0, 2646, 1588), (120, 72), (290000, 188000)),
    ('wide', (0, 0, 2646, 1588), (192, 64), (290000, 188000)),
    ('inset', (100, 200, 2646, 1588), (120, 72), (290000, 188000)),
    ('positive', (130, 110, 2776, 1698), (120, 72), (290000, 188000)),
    ('negative', (-260, -340, 2386, 1248), (120, 72), (290000, 188000)),
    ('shallow', (0, 0, 2255, 1284), (120, 72), (290000, 188000)),
    ('ink-outside', (900, 650, 2646, 1588), (120, 72), (290000, 188000)),
    ('legacy-header', (-260, -340, 2386, 1248), (120, 72), None),
    ('fractional-millimeters', (-260, -340, 2386, 1248), (120, 72), (289500, 188490)),
    ('no-micrometers', (-260, -340, 2386, 1248), (120, 72), (0, 0)),
    ('empty', (0, 0, 0, 0), (120, 72), (290000, 188000)),
)
WRAPPED_CASES = ('word-import-emz', 'embedded-split')
INLINE_CASES = {
    'inline-before': ('Hello ', 'World', True),
    'inline-after': ('Hello', ' World', True),
    'inline-both': ('Hello ', ' World', True),
    'inline-balance-off': ('Hello ', ' World', False),
}


def record(kind, *fields):
    return struct.pack(f'<II{len(fields)}I', kind, 8 + 4 * len(fields), *fields)


def metafile(frame, micrometers, *, corner=None):
    def shape(*bounds):
        if corner is None:
            return record(43, *bounds)
        return record(44, *bounds, *corner)

    records = (
        record(37, 0x80000008),  # Select the stock null pen.
        record(39, 1, 0, 0x2050D0, 0),  # COLORREF stores BGR.
        record(37, 1),
        shape(10, 10, 89, 44),
        record(37, 0x80000000),
        record(40, 1),
        record(39, 1, 0, 0xD05020, 0),
        record(37, 1),
        shape(45, 25, 79, 52),
        record(37, 0x80000000),
        record(40, 1),
        record(14, 0, 16, 20),
    )
    extensions = () if micrometers is None else (0, 0, 0, *micrometers)
    # The capture machine's display, as Word records it in converted
    # metafiles. CAPTURE_DISPLAY_PIXELS in
    # crates/jade-docx-editor/src/windows_wmf.rs pins the same device.
    header_size = 88 + len(extensions) * 4
    header = struct.pack(
        f'<{header_size // 4}i', 1, header_size, 10, 10, 88, 51, *frame,
        0x464D4520, 0x10000, header_size + sum(map(len, records)), 1 + len(records),
        2, 0, 0, 0, 1470, 923, 290, 188, *extensions,
    )
    return header + b''.join(records)


def wmf_record(kind, *fields):
    return struct.pack(f'<IH{len(fields)}H', 3 + len(fields), kind, *fields)


def wrap_emf(payload, chunk_size):
    # GDI includes the enhanced original plus a simplified WMF preview.
    chunks = [payload[i:i + chunk_size] for i in range(0, len(payload), chunk_size)]
    records = []
    remaining = len(payload)
    for chunk in chunks:
        remaining -= len(chunk)
        header = struct.pack(
            '<IHHHIIIHIIIII', (44 + len(chunk)) // 2, 0x626, 15, 34 + len(chunk),
            0x43464D57, 1, 0x10000, 0, 0, len(chunks), len(chunk), remaining, len(payload),
        )
        records.append(header + chunk)
    records.extend((
        wmf_record(0x103, 8),  # MM_ANISOTROPIC
        wmf_record(0x20b, 0, 0),
        wmf_record(0x20c, 78, 134),
        wmf_record(0x2fa, 5, 0, 0, 65535, 255),
        wmf_record(0x12d, 0),
        wmf_record(0x2fc, 0, 0x50d0, 0x20, 0),
        wmf_record(0x12d, 1),
        wmf_record(0x41b, 45, 90, 10, 10),
        wmf_record(0x2fc, 0, 65535, 255, 0),
        wmf_record(0x12d, 2),
        wmf_record(0x1f0, 1),
        wmf_record(0x2fc, 0, 0x5020, 0xd0, 0),
        wmf_record(0x12d, 1),
        wmf_record(0x41b, 53, 80, 25, 45),
        wmf_record(0x12d, 2),
        wmf_record(0x1f0, 1),
        wmf_record(0),
    ))
    size = 18 + sum(map(len, records))
    header = struct.pack('<HHHIHIH', 1, 9, 0x300, size // 2, 3,
                         max(map(len, records)) // 2, 0)
    file = bytearray(header + b''.join(records))
    checksum = -sum(struct.unpack(f'<{size // 2}H', file)) & 0xffff
    struct.pack_into('<H', file, 18 + 22, checksum)
    return file


def cases():
    for name, frame, size, micrometers in CASES:
        yield name, size, 'emf', metafile(frame, micrometers)
    source = metafile((0, 0, 2646, 1588), (290000, 188000))
    for name, chunk_size in zip(WRAPPED_CASES, (len(source), 160)):
        yield name, (120, 72), 'wmf', wrap_emf(source, chunk_size)
    for name in INLINE_CASES:
        yield name, (120, 72), 'emf', source


def generate(fixtures, seed=ROOT / 'public/fixtures/image-inline.docx', *,
             picture_cases=cases, prefix=PREFIX):
    with ZipFile(seed) as archive:
        original = {name: archive.read(name) for name in archive.namelist()}
    request = original['word/document.xml'].decode()
    drawing = re.search(r'<w:r>(?:(?!<w:r>).)*?<w:drawing>.*?</w:drawing></w:r>', request)
    if drawing is None:
        raise ValueError('Expected the inline drawing in image-inline.docx')
    request, count = re.subn(
        r'(<w:body><w:p [^>]*>).*?(</w:p><w:sectPr\b)', lambda match:
        f'{match[1]}{drawing[0]}{match[2]}', request,
    )
    if count != 1:
        raise ValueError('Expected one inline paragraph in image-inline.docx')
    mode_tag = r'(<w:compatSetting[^>]*w:name="compatibilityMode"[^>]*w:val=")\d+(")'
    for mode in MODES:
        settings, count = re.subn(mode_tag, lambda match: f'{match[1]}{mode}{match[2]}',
                                  original['word/settings.xml'].decode())
        if count != 1:
            raise ValueError('Expected a compatibility mode in image-inline.docx')
        for name, (width, height), extension, media in picture_cases():
            parts = dict(original)
            parts['word/settings.xml'] = settings.encode()
            parts.pop('word/media/image1.png')
            filename = f'image1.{extension}'
            parts[f'word/media/{filename}'] = media
            parts['word/_rels/document.xml.rels'] = parts['word/_rels/document.xml.rels'].replace(
                b'image1.png', filename.encode(),
            )
            declaration = f'<Default Extension="{extension}" ContentType="image/x-{extension}"/></Types>'
            parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace(
                b'</Types>', declaration.encode(),
            )
            document, count = re.subn(
                r'(<(?:wp:extent|a:ext) cx=")\d+(" cy=")\d+("\s*/>)',
                lambda match: f'{match[1]}{width * 12700}{match[2]}{height * 12700}{match[3]}', request,
            )
            if count != 2:
                raise ValueError('Expected two image extents in image-inline.docx')
            if name in INLINE_CASES:
                before, after, balanced = INLINE_CASES[name]
                document = re.sub(
                    r'(<w:body><w:p [^>]*>)(.*?)(</w:p><w:sectPr\b)',
                    lambda match: f'{match[1]}{run(before)}{match[2]}{run(after)}{match[3]}',
                    document,
                )
                if not balanced:
                    parts['word/settings.xml'] = re.sub(
                        br'<w:balanceSingleByteDoubleByteWidth\b[^>]*/>',
                        b'<w:balanceSingleByteDoubleByteWidth w:val="0"/>',
                        parts['word/settings.xml'],
                    )
            parts['word/document.xml'] = document.encode()
            target = f'{prefix}{name}-compat{mode}.docx'
            write(fixtures / target, parts)
            yield target


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures'):
        print(name)
