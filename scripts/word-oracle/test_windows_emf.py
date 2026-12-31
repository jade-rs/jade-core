"""Small independent MS-EMF streams exercise extraction and rejection paths."""
import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest
from zipfile import ZipFile

from extract_windows_emf import emf_glyphs, extract, verify_visible_reference


def record(kind, body):
    return struct.pack('<II', kind, len(body) + 8) + body


def metafile(origin=600, mode=1, flags=4, rounded_printer=False):
    # A US Letter whole-page canvas, 600dpi, baseline at 84pt.
    text = 'A日'.encode('utf-16-le')
    text_record = bytearray(88)
    struct.pack_into('<II', text_record, 0, 84, 88)
    struct.pack_into('<Iff', text_record, 24, mode,
                     (21600 if rounded_printer else 21590) / 5100,
                     (27900 if rounded_printer else 27940) / 6600)
    struct.pack_into('<iiIII', text_record, 36, origin, 700, 2, 76, flags)
    struct.pack_into('<I', text_record, 72, 80)
    text_record[76:80] = text
    struct.pack_into('<ii', text_record, 80, 50, 100)
    records = [record(9, struct.pack('<ii', 5100, 6600)),
               record(22, struct.pack('<I', 24)), bytes(text_record),
               record(14, struct.pack('<III', 0, 0, 20))]
    header = bytearray(108)
    struct.pack_into('<II', header, 0, 1, 108)
    struct.pack_into('<iiii', header, 24, 0, 0,
                     21600 if rounded_printer else 21590,
                     27900 if rounded_printer else 27940)
    struct.pack_into('<IIII', header, 40, 0x464d4520, 0x10000,
                     108 + sum(map(len, records)), 1 + len(records))
    return bytes(header) + b''.join(records)


def advanced_text():
    text = bytearray(metafile(mode=2)[136:224])
    struct.pack_into('<ff', text, 28, 0., 0.)
    return bytes(text)


def utf16_metafile(text, advances, pdy=False):
    encoded = text.encode('utf-16-le') if isinstance(text, str) else text
    count = len(encoded) // 2
    stride = 2 if pdy else 1
    assert len(advances) == count * stride
    dx_at = (76 + len(encoded) + 3) // 4 * 4
    size = dx_at + len(advances) * 4
    text_record = bytearray(size)
    struct.pack_into('<II', text_record, 0, 84, size)
    struct.pack_into('<Iff', text_record, 24, 1, 21590 / 5100, 27940 / 6600)
    struct.pack_into('<iiIII', text_record, 36, 600, 700, count, 76,
                     4 | (0x2000 if pdy else 0))
    struct.pack_into('<I', text_record, 72, dx_at)
    text_record[76:76 + len(encoded)] = encoded
    struct.pack_into('<' + 'i' * len(advances), text_record, dx_at, *advances)
    base = metafile()
    header = bytearray(base[:108])
    records = [base[108:124], base[124:136], bytes(text_record), base[224:]]
    struct.pack_into('<II', header, 48, 108 + sum(map(len, records)), 1 + len(records))
    return bytes(header) + b''.join(records)


def advanced_metafile(commands):
    base = metafile()
    header = bytearray(base[:108])
    records = [base[108:124], base[124:136], *commands, base[224:]]
    struct.pack_into('<ii', header, 72, 5100, 6600)
    struct.pack_into('<II', header, 48, 108 + sum(map(len, records)), 1 + len(records))
    return bytes(header) + b''.join(records)


def world_translation(x, y, mode=2):
    return record(36, struct.pack('<6fI', 1., 0., 0., 1., x, y, mode))


class DrawingOriginTests(unittest.TestCase):
    def test_original_word_supplementary_origins_match_independent_pdf(self):
        # Word's EMF counts UTF-16 units; its independently exported PDF
        # supplies scalar origins. Keep the actual Word version and bytes.
        from check_platform_coordinates import compare, pdf_origins
        root = Path(__file__).resolve().parents[2]
        identity = '20261114T004322231Z-e7a4d03f'
        archive = root / ('tests/word-oracle/windows/observations/'
                          f'word-16.0.19127.20936/{identity}.zip')
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(),
                         '6db9fe587c96ffd300c52d301b17e32969897e9a6aae47bd39fefbc27e2ed02c')
        with ZipFile(archive) as bundle, tempfile.TemporaryDirectory() as directory:
            capture = json.loads(bundle.read('capture.json').decode('utf-8-sig'))
            self.assertEqual(capture['capture_id'], identity)
            self.assertEqual(capture['word']['product_version'], '16.0.19127.20936')
            self.assertEqual(capture['word']['executable_sha256'],
                             '7cdd5aac841376d950db492b3a8f026d422844dc7a07787b6d0240f606501312')
            document, = [d for d in capture['documents']
                         if d['name'] == 'ww14-math-display-italic-wrap-after-mac-a2f060af']
            source = bundle.read('inputs/' + document['name'] + '.docx')
            self.assertEqual(hashlib.sha256(source).hexdigest(),
                             'a2f060af3124b2a24f9dbd26ad577e867638d49ff84b20b0aa6289a7e558e42a')
            self.assertEqual(source, (root / 'tests/word-oracle/mac-elsa-synthetic/'
                                     'math-display-italic-wrap-after-mac/source.docx').read_bytes())
            glyphs = []
            for page in document['metafiles']:
                raw = bundle.read(page['file'])
                self.assertEqual(hashlib.sha256(raw).hexdigest(), page['sha256'])
                glyphs.extend(emf_glyphs(raw, page['page'], page['width_pt'], page['height_pt']))
            pdf = Path(directory) / 'original.pdf'
            raw = bundle.read(document['pdf'])
            self.assertEqual(hashlib.sha256(raw).hexdigest(), document['pdf_sha256'])
            pdf.write_bytes(raw)
            emf = dict(page_count=document['pages'],
                       glyphs=[g for g in glyphs if ord(g[1]) > 0xffff])
            independent = pdf_origins(pdf)
            independent['glyphs'] = [g for g in independent['glyphs'] if ord(g[1]) > 0xffff]
            self.assertEqual(len(emf['glyphs']), 52)
            self.assertEqual(len(independent['glyphs']), 52)
            self.assertEqual(compare(independent, emf, 'original Word supplementary origins'), 52)

    def test_supplementary_scalar_consumes_both_utf16_advances(self):
        data = utf16_metafile('A😀日', [50, 80, 20, 100])
        self.assertEqual(emf_glyphs(data, 1, 612, 792),
                         [[1, 'A', 72, 84], [1, '😀', 78, 84], [1, '日', 90, 84]])

    def test_surrogate_advances_consume_both_pdy_axes(self):
        data = utf16_metafile('A😀日', [50, 1, 70, 2, 30, -1, 100, 0], pdy=True)
        found = emf_glyphs(data, 1, 612, 792)
        self.assertEqual([g[:2] for g in found], [[1, 'A'], [1, '😀'], [1, '日']])
        for glyph, expected in zip(found, [(72, 84), (78, 84.12), (90, 84.24)]):
            for actual, value in zip(glyph[2:], expected):
                self.assertAlmostEqual(actual, value)

    def test_adjacent_supplementary_scalars_do_not_shift_the_following_bmp_text(self):
        found = emf_glyphs(utf16_metafile('𠮷😀A', [10, 20, 30, 40, 50]), 1, 612, 792)
        self.assertEqual(found, [[1, '𠮷', 72, 84], [1, '😀', 75.6, 84], [1, 'A', 84, 84]])

    def test_unpaired_utf16_surrogates_remain_invalid_evidence(self):
        for raw in [b'\x3d\xd8', b'\x00\xde', b'\x3d\xd8A\x00']:
            with self.subTest(raw=raw), self.assertRaises(UnicodeDecodeError):
                emf_glyphs(utf16_metafile(raw, [10] * (len(raw) // 2)), 1, 612, 792)

    def test_advanced_translation_ignores_unused_record_scales(self):
        data = advanced_metafile([world_translation(10., 20.), advanced_text()])
        found = emf_glyphs(data, 1, 612, 792)
        self.assertEqual([row[:2] for row in found], [[1, 'A'], [1, '日']])
        for actual, expected in zip(found, [(73.2, 86.4), (79.2, 86.4)]):
            for coordinate, value in zip(actual[2:], expected):
                self.assertAlmostEqual(coordinate, value)

    def test_advanced_set_left_right_and_identity_preserve_absolute_positions(self):
        for mode, expected in [(1, (0., 0.)), (2, (40., 60.)),
                               (3, (40., 60.)), (4, (30., 40.))]:
            with self.subTest(mode=mode):
                data = advanced_metafile([world_translation(10., 20.),
                                          world_translation(30., 40., mode), advanced_text()])
                first = emf_glyphs(data, 1, 612, 792)[0]
                self.assertAlmostEqual(first[2], (600 + expected[0]) * .12)
                self.assertAlmostEqual(first[3], (700 + expected[1]) * .12)

    def test_saved_dc_restores_world_translation(self):
        data = advanced_metafile([
            record(33, b''), world_translation(100., 200.), advanced_text(),
            record(34, struct.pack('<i', -1)), advanced_text(),
        ])
        first, _, restored, _ = emf_glyphs(data, 1, 612, 792)
        self.assertEqual(first, [1, 'A', 84., 108.])
        self.assertEqual(restored, [1, 'A', 72., 84.])

    def test_unvalidated_advanced_units_rotation_and_scale_still_fail(self):
        for linear in [(1.1, 0., 0., 1.), (0., 1., -1., 0.)]:
            data = advanced_metafile([
                record(35, struct.pack('<6f', *linear, 0., 0.)), advanced_text(),
            ])
            with self.assertRaisesRegex(ValueError, 'mode, alignment or transform'):
                emf_glyphs(data, 1, 612, 792)
        data = bytearray(advanced_metafile([advanced_text()]))
        struct.pack_into('<ii', data, 72, 1000, 1000)
        with self.assertRaisesRegex(ValueError, 'device-pixel canvas'):
            emf_glyphs(data, 1, 612, 792)

    def test_raw_origin_and_advances_convert_without_alignment(self):
        self.assertEqual(emf_glyphs(metafile(), 1, 612, 792),
                         [[1, 'A', 72, 84], [1, '日', 78, 84]])

    def test_shifted_origin_is_not_normalized_back(self):
        actual = emf_glyphs(metafile(origin=636), 1, 612, 792)
        self.assertAlmostEqual(actual[0][2], 76.32)
        self.assertGreater(abs(actual[0][2] - 72), 0.375)

    def test_word_canvas_is_independent_of_rounded_printer_millimetres(self):
        self.assertEqual(emf_glyphs(metafile(rounded_printer=True), 1, 612, 792),
                         emf_glyphs(metafile(), 1, 612, 792))

    def test_truncated_and_appended_streams_are_rejected(self):
        for data in [b'', metafile()[:-1], metafile() + b'junk']:
            with self.subTest(size=len(data)), self.assertRaises(ValueError):
                emf_glyphs(data, 1, 612, 792)

    def test_numeric_latin_flag_preserves_symbol_bullets_and_their_origins(self):
        def symbols(flags, text):
            return metafile(flags=flags).replace(
                'A日'.encode('utf-16-le'), text.encode('utf-16-le'))

        bullets = '\uf06c\uf0d8'
        self.assertEqual(emf_glyphs(symbols(0x0804, bullets), 1, 612, 792),
                         emf_glyphs(symbols(4, bullets), 1, 612, 792))
        with self.assertRaisesRegex(ValueError, 'numeric substitution'):
            emf_glyphs(symbols(0x0804, '١٢'), 1, 612, 792)
        with self.assertRaisesRegex(ValueError, 'Unsupported text options'):
            emf_glyphs(symbols(0x0404, '12'), 1, 612, 792)

    def test_glyph_indices_and_other_graphics_modes_are_not_guessed(self):
        for data in [metafile(mode=2), metafile(flags=0x10), metafile(flags=0x80)]:
            with self.assertRaises(ValueError):
                emf_glyphs(data, 1, 612, 792)

    def test_wrong_paper_and_string_or_advance_bounds_are_rejected(self):
        with self.assertRaises(ValueError):
            emf_glyphs(metafile(), 1, 300, 792)
        # Header + canvas + text alignment place the text record at byte 136.
        for field in [48, 72]:
            data = bytearray(metafile())
            struct.pack_into('<I', data, 136 + field, 0xffffffff)
            with self.assertRaises(ValueError):
                emf_glyphs(data, 1, 612, 792)

    def test_rotated_font_is_not_interpreted_as_horizontal_text(self):
        font = bytearray(360)
        struct.pack_into('<I', font, 0, 1)
        struct.pack_into('<i', font, 12, 900)
        data = bytearray(metafile())
        inserted = record(82, bytes(font)) + record(37, struct.pack('<I', 1))
        data[136:136] = inserted
        struct.pack_into('<I', data, 48, len(data))
        struct.pack_into('<I', data, 52, 7)
        with self.assertRaisesRegex(ValueError, 'mode, alignment or transform'):
            emf_glyphs(data, 1, 612, 792)

    def test_capture_hashes_page_order_and_full_word_build_are_required(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            data = metafile()
            (root / 'page.emf').write_bytes(data)
            pdf = b'independent Word PDF companion'
            (root / 'probe.pdf').write_bytes(pdf)
            page = dict(page=1, file='page.emf', sha256=hashlib.sha256(data).hexdigest(),
                        width_pt=612, height_pt=792)
            capture = dict(schema=2, status='complete', platform='windows',
                           word=dict(product_version='16.0.19127.20860'),
                           capture_id='20261103T000000000Z-1234abcd', captured_at_utc='capture-time',
                           documents=[dict(name='probe', sha256='source-hash', pdf='probe.pdf',
                                           pdf_sha256=hashlib.sha256(pdf).hexdigest(), pages=1, metafiles=[page])])
            manifest = root / 'capture.json'

            def write():
                manifest.write_text(json.dumps(capture), encoding='utf-8')

            write()
            self.assertEqual(len(extract(manifest)['fixtures'][0]['glyphs']), 2)
            page['page'] = 2
            write()
            with self.assertRaisesRegex(ValueError, 'pages'):
                extract(manifest)
            page['page'] = 1
            capture['word']['product_version'] = '16.0'
            write()
            with self.assertRaisesRegex(ValueError, 'version'):
                extract(manifest)
            capture['word']['product_version'] = '16.0.19127.20860'
            write()
            (root / 'page.emf').write_bytes(data + b'tampered')
            with self.assertRaisesRegex(ValueError, 'changed'):
                extract(manifest)


class VisiblePdfProofTests(unittest.TestCase):
    """Synthetic clipped text proves the extra visible plane cannot be skipped."""
    def setUp(self):
        import pymupdf
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root/'inputs').mkdir()
        source = b'synthetic DOCX integrity input'
        (self.root/'inputs/probe.docx').write_bytes(source)
        doc = pymupdf.open()
        page = doc.new_page(width=100, height=100)
        page.insert_text((20,40), 'A', fontsize=12)
        page.insert_text((20,90), 'B', fontsize=12)
        stream = page.get_contents()[-1]
        doc.update_stream(stream, b'q\n0 40 100 60 re W n\n'+doc.xref_stream(stream)+b'\nQ\n')
        pdf = doc.tobytes()
        (self.root/'probe.pdf').write_bytes(pdf)
        fixture = dict(name='probe', docx_sha256=hashlib.sha256(source).hexdigest(),
                       pdf_sha256=hashlib.sha256(pdf).hexdigest(), pdf_file='probe.pdf',
                       page_count=1, glyphs=[[1,'A',20.,40.],[1,'B',20.,90.]])
        self.full = dict(schema=2, platform='windows', word_product_version='16.0.19127.20860',
                         word=dict(product_version='16.0.19127.20860'), capture_id='synthetic',
                         captured_at_utc='2026-11-01T01:02:03Z', tolerance_pt=.375,
                         table_glyph_projection='unclipped', fixtures=[fixture])
        self.visible = dict(self.full, table_glyph_projection='visible',
                            pdf_text_flags=pymupdf.TEXTFLAGS_RAWDICT,
                            extractor=f'PyMuPDF {pymupdf.VersionBind}',
                            fixtures=[dict(fixture, glyphs=[[1,'A',20.,40.]])])
        self.entry = dict(visible_reference='strict-visible.json', visible_glyph_count=1)
        self.write()

    def write(self):
        (self.root/'strict-visible.json').write_bytes((json.dumps(self.visible)+'\n').encode())

    def verify(self):
        return verify_visible_reference(self.root, self.entry, self.full, self.full)

    def test_original_visible_pdf_plane_is_independent_of_hidden_text(self):
        self.assertEqual(self.verify(), 1)
        self.assertEqual(len(self.full['fixtures'][0]['glyphs']), 2)

    def test_shifted_missing_reordered_or_repaginated_visible_text_is_rejected(self):
        variants = [[[1,'A',21.,40.]], [], [[1,'B',20.,40.]], [[2,'A',20.,40.]]]
        for glyphs in variants:
            with self.subTest(glyphs=glyphs):
                self.visible['fixtures'][0]['glyphs'] = glyphs
                self.write()
                with self.assertRaisesRegex(ValueError, 'Visible origins'):
                    self.verify()

    def test_missing_visible_reference_is_rejected(self):
        self.entry.pop('visible_reference')
        with self.assertRaisesRegex(ValueError, 'require a visible reference'):
            self.verify()

    def test_clipping_flags_and_word_build_are_not_interchangeable(self):
        self.visible['pdf_text_flags'] &= ~64
        self.write()
        with self.assertRaisesRegex(ValueError, 'flags or decoder'):
            self.verify()
        self.visible['pdf_text_flags'] |= 64
        self.visible['word_product_version'] = '16.0.20000.10000'
        self.write()
        with self.assertRaisesRegex(ValueError, 'provenance'):
            self.verify()

    def test_source_docx_tampering_is_rejected(self):
        (self.root/'inputs/probe.docx').write_bytes(b'tampered')
        with self.assertRaisesRegex(ValueError, 'source DOCX'):
            self.verify()

    def test_visible_coverage_floor_cannot_be_lowered(self):
        self.entry['visible_glyph_count'] = 0
        with self.assertRaisesRegex(ValueError, 'coverage'):
            self.verify()


def glyph_index_font_record(name='Bound Face',weight=400,italic=False,handle=5):
 r=bytearray(104);struct.pack_into('<III',r,0,82,104,handle);struct.pack_into('<i',r,28,weight);r[32]=int(italic);v=name.encode('utf-16-le');r[40:40+len(v)]=v;return bytes(r)
def glyph_index_text_record(flags=0x14,pdy=False):
 r=bytearray(96 if pdy else 88);struct.pack_into('<II',r,0,84,len(r));struct.pack_into('<Iff',r,24,2,0.,0.);struct.pack_into('<iiIII',r,36,600,700,2,76,flags|(0x2000 if pdy else 0));struct.pack_into('<I',r,72,80);struct.pack_into('<HH',r,76,7,8);v=[50,20,100,30] if pdy else [50,100];struct.pack_into('<'+'i'*len(v),r,80,*v);return bytes(r)
def glyph_index_stream(*commands):return advanced_metafile(list(commands))
def resolve_synthetic_glyph(identity,gid):
 if identity!=('Bound Face',400,False):raise ValueError('Unbound font identity')
 return {7:'\U0001f642',8:'A'}[gid]
class GlyphIndexOriginTests(unittest.TestCase):
 def test_explicit_font_bound_mapping_and_supplementary_one_index_advance(self):
  d=glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),glyph_index_text_record());self.assertEqual(emf_glyphs(d,1,612,792,glyph_index_resolver=resolve_synthetic_glyph),[[1,'\U0001f642',72.,84.],[1,'A',78.,84.]])
 def test_no_implicit_mapping(self):
  with self.assertRaisesRegex(ValueError,'Unsupported text options'):emf_glyphs(glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),glyph_index_text_record()),1,612,792)
 def test_selected_font_required(self):
  with self.assertRaisesRegex(ValueError,'selected font identity'):emf_glyphs(glyph_index_stream(glyph_index_text_record()),1,612,792,glyph_index_resolver=resolve_synthetic_glyph)
 def test_style_identity_not_guessed(self):
  with self.assertRaisesRegex(ValueError,'Unbound font'):emf_glyphs(glyph_index_stream(glyph_index_font_record(weight=700),record(37,struct.pack('<I',5)),glyph_index_text_record()),1,612,792,glyph_index_resolver=resolve_synthetic_glyph)
 def test_pdy_consumes_one_pair_per_glyph_index(self):
  g=emf_glyphs(glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),glyph_index_text_record(pdy=True)),1,612,792,glyph_index_resolver=resolve_synthetic_glyph);self.assertAlmostEqual(g[1][3],86.4);self.assertEqual(g[1][2],78.)
 def test_dc_restore_restores_font_identity(self):
  d=glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),record(33,b''),glyph_index_font_record('Other',700,True,6),record(37,struct.pack('<I',6)),record(34,struct.pack('<i',-1)),glyph_index_text_record());self.assertEqual(len(emf_glyphs(d,1,612,792,glyph_index_resolver=resolve_synthetic_glyph)),2)
 def test_ambiguous_unicode_mapping_rejected(self):
  for bad in ['ab','',chr(0xd800),None]:
   with self.subTest(bad=repr(bad)),self.assertRaisesRegex(ValueError,'unambiguous Unicode scalar'):emf_glyphs(glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),glyph_index_text_record()),1,612,792,glyph_index_resolver=lambda *args:bad)
 def test_other_unsupported_flags_still_fail(self):
  with self.assertRaisesRegex(ValueError,'Unsupported text options'):emf_glyphs(glyph_index_stream(glyph_index_font_record(),record(37,struct.pack('<I',5)),glyph_index_text_record(0x94)),1,612,792,glyph_index_resolver=resolve_synthetic_glyph)


if __name__ == '__main__':
    unittest.main()
