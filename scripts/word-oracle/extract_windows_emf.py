"""Extract absolute Word drawing origins from Page.EnhMetaFileBits.

MS-EMF EMR_EXTTEXTOUTW supplies page-unit coordinates and character advances.
The whole-page logical canvas maps to Word's exact PageSetup dimensions.
This avoids printer drivers' rounded millimetre sizes (e.g. 216x279mm for
US Letter). No glyph alignment or fitted scale/offset is used.
Unsupported text modes fail instead of being guessed.

https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-emf/a59a79ac-328e-492d-a34d-e02727af6edf
https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-emf/dd585d0a-5d7c-4034-963a-1141af836972
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import struct
import unicodedata


def _integer_reference_canvas(scale, canvas, frame, device, millimeters, page_points):
    # Recognize Word whole-page canvases with integer device/frame rounding.
    # EMF records page-space/.01mm factors as FLOAT; the reference device has
    # integer pixel and millimetre extents, and the frame includes its end edge.
    if min(device) <= 0 or min(millimeters) <= 0:
        return False
    for axis in (0, 1):
        reference_scale = millimeters[axis] * 100.0 / device[axis]
        expected_float = struct.unpack('<f', struct.pack('<f', reference_scale))[0]
        if scale[axis] != expected_float:
            return False
        twips = round(page_points[axis] * 20)
        if twips <= 0 or abs(page_points[axis] * 20 - twips) > 1e-6:
            return False
        # Infer DPI from the logical pixel extent and exact Word twips.
        # Rounding the reference millimetres can bias its DPI by one.
        dpi = round(canvas[axis] * 1440 / twips)
        if dpi <= 0 or abs(device[axis] * 25.4 / dpi - millimeters[axis]) > 0.5:
            return False
        # The page edge is stored in 1/4096 pt before it is rounded to
        # printer pixels. For example, 11898 twips lies just below the
        # nominal 4957.5-dot tie at 600 dpi after that first conversion.
        units = (twips * 4096 + 10) // 20
        dots = (units * dpi + 36 * 4096) // (72 * 4096)
        if canvas[axis] != dots:
            return False
        if abs(reference_scale * canvas[axis] - frame[axis]) > 0.5 * reference_scale + 1.0:
            return False
    return True


def emf_glyphs(data, page, width_pt, height_pt, graphics_modes=None, *,
               glyph_index_resolver=None, outside_text_clip=None):
    if len(data) < 88 or len(data) > 64 * 1024 * 1024:
        raise ValueError('Invalid EMF size')
    if struct.unpack_from('<II', data)[0] != 1 or struct.unpack_from('<I', data, 40)[0] != 0x464d4520:
        raise ValueError('Invalid EMF header')
    if struct.unpack_from('<I', data, 48)[0] != len(data):
        raise ValueError('Truncated or appended EMF')
    expected_records = struct.unpack_from('<I', data, 52)[0]
    left, top, right, bottom = struct.unpack_from('<iiii', data, 24)
    if left != 0 or top != 0 or right <= 0 or bottom <= 0:
        raise ValueError('EMF must describe a whole-page canvas at zero origin')
    # Text alignment and transformations are saved/restored with the DC.
    state = dict(alignment=0, unsupported_transform=False, canvas=None, rotated_font=False)
    canvas = None
    # GM_ADVANCED ignores exScale/eyScale. Only whole-page device-pixel
    # canvases and pure translations have an independently checked mapping.
    device = struct.unpack_from('<ii', data, 72)
    millimeters = struct.unpack_from('<ii', data, 80)
    state['world_translation'] = (0.0, 0.0)
    fonts = {}
    font_identities = {}
    state["font_identity"] = None
    if not all(math.isfinite(v) and v > 0 for v in (width_pt, height_pt)):
        raise ValueError('Invalid Word paper dimensions')
    if abs(width_pt * 25.4 / 0.72 - right) > 100 or abs(height_pt * 25.4 / 0.72 - bottom) > 100:
        raise ValueError('Word paper does not match the recorded EMF page')
    stack, glyphs = [], []
    offset, records, eof = 0, 0, False
    while offset < len(data):
        if offset + 8 > len(data):
            raise ValueError('Truncated EMF record')
        kind, size = struct.unpack_from('<II', data, offset)
        if size < 8 or size % 4 or offset + size > len(data) or eof:
            raise ValueError('Invalid EMF record bounds')
        record = data[offset:offset + size]
        if kind == 9:
            if size != 16:
                raise ValueError('Invalid logical canvas')
            extent = struct.unpack_from('<ii', record, 8)
            if min(extent) <= 0 or (canvas is not None and extent != canvas):
                raise ValueError('Unsupported nested logical canvas')
            canvas = state['canvas'] = extent
        elif kind == 22:
            if size != 12:
                raise ValueError('Invalid text alignment record')
            state['alignment'] = struct.unpack_from('<I', record, 8)[0]
        elif kind == 82:
            if size < 104:
                raise ValueError('Truncated font record')
            handle = struct.unpack_from('<I', record, 8)[0]
            angles = struct.unpack_from('<ii', record, 20)
            family = record[40:104].decode('utf-16-le').split('\0')[0]
            fonts[handle] = angles != (0, 0) or family.startswith('@')
            font_identities[handle] = (family, struct.unpack_from('<i', record, 28)[0], bool(record[32]))
        elif kind == 37:
            if size != 12:
                raise ValueError('Invalid object selection')
            handle = struct.unpack_from('<I', record, 8)[0]
            if handle in fonts:
                state['rotated_font'] = fonts[handle]
                state['font_identity'] = font_identities[handle]
            elif handle in (0x8000000a, 0x8000000b, 0x8000000c, 0x8000000d, 0x80000010, 0x80000011):
                state['rotated_font'] = False
                state['font_identity'] = None
        elif kind == 40:
            if size != 12:
                raise ValueError('Invalid object deletion')
            fonts.pop(struct.unpack_from('<I', record, 8)[0], None)
            font_identities.pop(struct.unpack_from('<I', record, 8)[0], None)
        elif kind == 33:
            stack.append(state.copy())
        elif kind == 34:
            if size != 12:
                raise ValueError('Invalid RestoreDC')
            relative = struct.unpack_from('<i', record, 8)[0]
            if relative >= 0 or -relative > len(stack):
                raise ValueError('Unsupported RestoreDC index')
            state = stack[relative]
            del stack[relative:]
        elif kind in (10, 12):
            if size != 16:
                raise ValueError('Invalid mapping origin')
            if struct.unpack_from('<ii', record, 8) != (0, 0):
                state['unsupported_transform'] = True
        elif kind in (35, 36):
            if size != (32 if kind == 35 else 36):
                raise ValueError('Invalid world transform record')
            matrix = struct.unpack_from('<6f', record, 8)
            operation = 4 if kind == 35 else struct.unpack_from('<I', record, 32)[0]
            translation = matrix[4:] if (matrix[:4] == (1.0, 0.0, 0.0, 1.0)
                                         and all(math.isfinite(v) for v in matrix)) else None
            if operation == 1:
                state['world_translation'] = (0.0, 0.0)
            elif operation == 4:
                state['world_translation'] = translation
            elif operation in (2, 3):
                previous = state['world_translation']
                state['world_translation'] = (tuple(a + b for a, b in zip(previous, translation))
                                               if previous is not None and translation is not None
                                               else None)
            else:
                state['world_translation'] = None
        elif kind in (17, 98, 115, 119, 120):
            # These may alter text placement beyond the per-record scale.
            # Preserve the raw file; require explicit support before promotion.
            state['unsupported_transform'] = True
        elif kind in (83, 96, 97, 108):
            raise ValueError(f'Unsupported text drawing record {kind}')
        elif kind == 84:
            if size < 76:
                raise ValueError('Truncated Unicode text record')
            mode = struct.unpack_from('<I', record, 24)[0]
            scale_x, scale_y = struct.unpack_from('<ff', record, 28)
            x, y, count, text_at, flags = struct.unpack_from('<iiIII', record, 36)
            dx_at = struct.unpack_from('<I', record, 72)[0]
            translation = state['world_translation']
            if mode not in (1, 2) or state['alignment'] not in (24, 26) or state['unsupported_transform'] or state['rotated_font'] or state['canvas'] is None or translation is None:
                raise ValueError('Unsupported graphics mode, alignment or transform')
            if mode == 1:
                if translation != (0.0, 0.0):
                    raise ValueError('Compatible text has a nonidentity world transform')
                if not all(math.isfinite(v) and v > 0 for v in (scale_x, scale_y)):
                    raise ValueError('Invalid drawing-unit scale')
                if abs(scale_x * canvas[0] - right) > 2 or abs(scale_y * canvas[1] - bottom) > 2:
                    if not _integer_reference_canvas((scale_x, scale_y), canvas, (right, bottom),
                                                     device, millimeters, (width_pt, height_pt)):
                        raise ValueError('Text scale does not describe the whole-page canvas')
            elif device != state['canvas'] or min(device) <= 0:
                raise ValueError('Advanced text requires a whole-page device-pixel canvas')
            if graphics_modes is not None:
                graphics_modes.add(mode)
            allowed_flags = 0x2006
            if flags & 0x10:
                if glyph_index_resolver is not None:
                    allowed_flags |= 0x10
            else:
                allowed_flags |= 0x0800  # ETO_NUMERICSLATIN, checked below
            if flags & ~allowed_flags:
                raise ValueError(f'Unsupported text options {flags:#x}')
            stride = 2 if flags & 0x2000 else 1
            if count > 1_000_000 or text_at < 76 or text_at + count * 2 > size:
                raise ValueError('Invalid UTF-16 string bounds')
            if dx_at < 76 or dx_at + count * stride * 4 > size:
                raise ValueError('Missing or truncated character advances')
            if flags & 0x10:
                if state['font_identity'] is None:
                    raise ValueError('Glyph indexes lack a selected font identity')
                indices = struct.unpack_from('<' + 'H' * count, record, text_at)
                scalars = [glyph_index_resolver(state['font_identity'], index) for index in indices]
                if any(not isinstance(c, str) or len(c) != 1 or 0xd800 <= ord(c) <= 0xdfff
                       for c in scalars):
                    raise ValueError('Glyph index must resolve to one unambiguous Unicode scalar')
                text = ''.join(scalars)
            else:
                text = record[text_at:text_at + count * 2].decode('utf-16-le')
                # Word also sets ETO_NUMERICSLATIN on symbol-font bullets.
                # The record is literal when no decimal digit can be replaced.
                # Keep rejecting any run that might require substitution.
                if flags & 0x0800 and any(c.isdecimal() and not c.isascii() for c in text):
                    raise ValueError('Unsupported numeric substitution in text')
            advances = struct.unpack_from('<' + 'i' * (count * stride), record, dx_at)
            # Word emits a right-aligned space after RTL paragraph text.
            # A whitespace record has no visible origins to compare.
            if state['alignment'] == 26 and any(not char.isspace() for char in text):
                raise ValueError('Unsupported right-aligned visible text')
            clip = None
            if outside_text_clip is not None and flags & 4:
                clip = struct.unpack_from('<iiii', record, 56)
            # Word paints the recorded whole-page canvas onto its own paper.
            # EMF printer millimetres can be rounded; PageSetup points retain
            # twip precision. This conversion uses no native glyph positions.
            pt_x, pt_y = width_pt / canvas[0], height_pt / canvas[1]
            unit_index = 0
            for char in text:
                if not char.isspace() and unicodedata.category(char) != 'Cc':
                    target = glyphs
                    if clip is not None and not (clip[0] <= x < clip[2] and clip[1] <= y < clip[3]):
                        target = outside_text_clip
                    target.append([page, char, (x + translation[0]) * pt_x,
                                   (y + translation[1]) * pt_y])
                # EMR_EXTTEXTOUTW indexes its advances by UTF-16 code unit,
                # while Python iterates Unicode scalars. A supplementary
                # character paints once and consumes both recorded advances.
                next_unit = unit_index + (1 if flags & 0x10 else (2 if ord(char) > 0xffff else 1))
                x += sum(advances[unit_index * stride:next_unit * stride:stride])
                if stride == 2:
                    y += sum(advances[unit_index * stride + 1:next_unit * stride:stride])
                unit_index = next_unit
        elif kind == 14:
            eof = True
        offset += size
        records += 1
    if not eof or records != expected_records or stack:
        raise ValueError('Incomplete EMF record/DC stream')
    return glyphs


def extract(manifest_path):
    manifest_path = Path(manifest_path)
    capture = json.loads(manifest_path.read_text(encoding='utf-8-sig'))
    if capture.get('schema') != 2 or capture.get('status') != 'complete' or capture.get('platform') != 'windows':
        raise ValueError('Only complete versioned Word captures can become evidence')
    version = capture['word']['product_version']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('Complete Word product version required')
    fixtures = []
    graphics_modes = set()
    for item in capture['documents']:
        pdf_name = item['pdf']
        if '/' in pdf_name or '\\' in pdf_name or pdf_name in ('', '.', '..'):
            raise ValueError('PDF must belong to the capture directory')
        if hashlib.sha256((manifest_path.parent / pdf_name).read_bytes()).hexdigest() != item['pdf_sha256']:
            raise ValueError('Companion Word PDF changed')
        pages = item.get('metafiles', [])
        if [p['page'] for p in pages] != list(range(1, item['pages'] + 1)):
            raise ValueError('Missing, duplicate or reordered Word metafile pages')
        glyphs = []
        for page in pages:
            name = page['file']
            if '/' in name or '\\' in name or name in ('', '.', '..'):
                raise ValueError('Metafile must belong to the capture directory')
            data = (manifest_path.parent / name).read_bytes()
            if hashlib.sha256(data).hexdigest() != page['sha256']:
                raise ValueError(f'Word metafile changed: {name}')
            glyphs.extend(emf_glyphs(data, page['page'], page['width_pt'], page['height_pt'], graphics_modes))
        fixtures.append(dict(name=item['name'], docx_sha256=item['sha256'],
                             pdf_sha256=item['pdf_sha256'], pdf_file=item['pdf'],
                             metafiles=pages, page_count=item['pages'], glyphs=glyphs))
    result = dict(schema=2, platform='windows', word_product_version=version,
                word=capture['word'], capture_id=capture['capture_id'],
                captured_at_utc=capture['captured_at_utc'],
                coordinate_source='Word Page.EnhMetaFileBits / MS-EMF',
                extractor='MS-EMF GM_COMPATIBLE baseline Unicode origins v1',
                tolerance_pt=0.375, fixtures=fixtures)
    if 2 in graphics_modes:
        result['extractor'] = 'MS-EMF compatible/advanced translated baseline Unicode origins v2'
    projection = capture.get('table_glyph_projection', 'visible')
    if projection not in ('visible', 'unclipped'):
        raise ValueError('Unknown table glyph projection')
    if projection == 'unclipped':
        result['table_glyph_projection'] = projection
    return result


def verify_visible_reference(directory, entry, full, selected):
    """Independently reconstruct the additional visible PDF plane, without fits."""
    if full.get('table_glyph_projection', 'visible') != 'unclipped':
        return 0
    import pymupdf
    filename = entry.get('visible_reference', '')
    if not filename or '/' in filename or '\\' in filename or filename in ('.', '..'):
        raise ValueError('Unclipped captures require a visible reference in the same directory')
    visible = json.loads((directory/filename).read_text(encoding='utf-8'))
    for key in ('word_product_version', 'word', 'capture_id', 'captured_at_utc', 'tolerance_pt'):
        if visible[key] != full[key]:
            raise ValueError('Visible reference provenance differs from Word drawing evidence')
    if (visible.get('table_glyph_projection') != 'visible'
            or visible.get('pdf_text_flags') != pymupdf.TEXTFLAGS_RAWDICT
            or visible.get('extractor') != f'PyMuPDF {pymupdf.VersionBind}'):
        raise ValueError('Visible PDF extraction flags or decoder differ')
    expected_names = {item['name'] for item in selected['fixtures']}
    by_name = {item['name']: item for item in visible['fixtures']}
    if set(by_name) != expected_names or len(by_name) != len(visible['fixtures']):
        raise ValueError('Visible reference is missing or duplicating required fixtures')
    checked = 0
    for original in selected['fixtures']:
        name = original['name']
        if '/' in name or '\\' in name or name in ('', '.', '..'):
            raise ValueError('Invalid source fixture name')
        if hashlib.sha256((directory/'inputs'/(name+'.docx')).read_bytes()).hexdigest() != original['docx_sha256']:
            raise ValueError('Archived source DOCX changed')
        glyphs = []
        doc = pymupdf.open(directory/original['pdf_file'])
        if len(doc) != original['page_count']:
            raise ValueError('Visible PDF page count changed')
        for page_number, page in enumerate(doc, 1):
            for block in page.get_text('rawdict', flags=visible['pdf_text_flags'])['blocks']:
                for line in block.get('lines', []):
                    for span in line['spans']:
                        glyphs.extend([page_number, char['c'], *char['origin']]
                                      for char in span['chars'] if not char['c'].isspace())
        expected = dict(name=name, docx_sha256=original['docx_sha256'],
                        pdf_sha256=original['pdf_sha256'], pdf_file=original['pdf_file'],
                        page_count=original['page_count'], glyphs=glyphs)
        if by_name[name] != expected:
            raise ValueError('Visible origins differ from original Word PDF')
        checked += len(glyphs)
    if checked != entry.get('visible_glyph_count'):
        raise ValueError('Visible glyph coverage differs from its registered count')
    return checked


def verify_index(index_path):
    index_path = Path(index_path)
    index = json.loads(index_path.read_text(encoding='utf-8'))
    checked = 0
    for entry in index['references']:
        directory = index_path.parent / entry['directory']
        reference = json.loads((directory / entry['reference']).read_text(encoding='utf-8'))
        if reference.get('coordinate_source') != 'Word Page.EnhMetaFileBits / MS-EMF':
            continue
        full = extract(directory / 'capture.json')
        if full != json.loads((directory / 'word-emf-reference.json').read_text(encoding='utf-8')):
            raise ValueError('Archived drawing origins differ from the raw Word EMFs')
        names = {f['name'] for f in reference['fixtures']}
        selected = dict(full, fixtures=[f for f in full['fixtures'] if f['name'] in names])
        if selected != reference or len(names) != entry['fixture_count']:
            raise ValueError('Strict drawing origins differ from the raw Word EMFs')
        verify_visible_reference(directory, entry, full, selected)
        checked += sum(len(f['glyphs']) for f in reference['fixtures'])
    return checked


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path, nargs='?')
    parser.add_argument('--verify', type=Path)
    parser.add_argument('--verify-index', type=Path)
    args = parser.parse_args()
    if args.verify_index:
        print(f'Verified {verify_index(args.verify_index)} raw Word drawing origins')
        raise SystemExit(0)
    if args.manifest is None:
        parser.error('manifest or --verify-index is required')
    reference = extract(args.manifest)
    if args.verify:
        if reference != json.loads(args.verify.read_text(encoding='utf-8')):
            raise ValueError('Archived drawing origins differ from the raw Word EMFs')
    else:
        target = args.manifest.parent / 'word-emf-reference.json'
        if target.exists():
            raise FileExistsError(f'Refusing to overwrite evidence: {target}')
        target.write_bytes((json.dumps(reference, ensure_ascii=False, indent=1) + '\n').encode('utf-8'))
        print(target)
