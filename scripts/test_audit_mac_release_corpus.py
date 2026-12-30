"""Focused checks for the release corpus audit's failure conditions."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
import warnings
from zipfile import ZipFile


SCRIPT = Path(__file__).with_name("audit-mac-release-corpus.py")
SPEC = importlib.util.spec_from_file_location("audit_mac_release_corpus", SCRIPT)
assert SPEC and SPEC.loader
audit = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(audit)


class CorpusAuditTests(unittest.TestCase):
    def test_style_boolean_spelling_preserves_presence_and_value(self) -> None:
        def document(property_xml: str) -> bytes:
            return (
                f'<w:document xmlns:w="{audit.WORD[1:-1]}">'
                f'<w:r><w:rPr>{property_xml}</w:rPr><w:t>A</w:t></w:r>'
                '</w:document>'
            ).encode()

        for tag in ("b", "i", "bCs", "iCs"):
            with self.subTest(tag=tag):
                enabled = audit.structural_sequence(document(f'<w:{tag}/>'))
                disabled = audit.structural_sequence(document(f'<w:{tag} w:val="false"/>'))
                for value in ("1", "true", "on"):
                    self.assertEqual(enabled, audit.structural_sequence(
                        document(f'<w:{tag} w:val="{value}"/>')))
                for value in ("0", "false", "off"):
                    self.assertEqual(disabled, audit.structural_sequence(
                        document(f'<w:{tag} w:val="{value}"/>')))
                self.assertNotEqual(enabled, disabled)
                for present in (enabled, disabled):
                    self.assertNotEqual(present, audit.structural_sequence(document("")))
                self.assertNotEqual(enabled, audit.structural_sequence(
                    document(f'<w:{tag} w:val="invalid"/>')))

    def test_structural_sequence_detects_reordered_elements(self) -> None:
        before = b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:bookmarkStart w:id="1"/><w:bookmarkEnd w:id="1"/></w:document>'
        after = b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="1"/></w:document>'
        self.assertNotEqual(audit.structural_sequence(before), audit.structural_sequence(after))

    def test_run_property_order_is_ignored_only_in_order_check(self) -> None:
        before = b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:rPr><w:rFonts w:ascii="A"/><w:sz w:val="12"/></w:rPr></w:document>'
        after = b'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:rPr><w:sz w:val="12"/><w:rFonts w:ascii="A"/></w:rPr></w:document>'
        self.assertNotEqual(audit.structural_sequence(before), audit.structural_sequence(after))
        self.assertEqual(audit.structural_sequence(before, False), audit.structural_sequence(after, False))

    def test_property_order_is_ignored_but_property_changes_are_not(self) -> None:
        def document(paragraph_properties: str) -> bytes:
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:p><w:pPr>{paragraph_properties}</w:pPr></w:p></w:document>"
            ).encode()

        before = document('<w:jc w:val="center"/><w:spacing w:after="0"/>')
        moved = document('<w:spacing w:after="0"/><w:jc w:val="center"/>')
        changed = document('<w:spacing w:after="120"/><w:jc w:val="center"/>')
        self.assertEqual(audit.structural_sequence(before, False), audit.structural_sequence(moved, False))
        self.assertNotEqual(audit.structural_sequence(before, False), audit.structural_sequence(changed, False))

    def test_legacy_inactive_grid_is_normalized_only_in_source(self) -> None:
        def document(grid_type: str, pitch: int = 360) -> bytes:
            return (
                f'<w:sectPr xmlns:w="{audit.WORD[1:-1]}">'
                f'<w:docGrid w:type="{grid_type}" w:linePitch="{pitch}"/></w:sectPr>'
            ).encode()

        expected = audit.structural_sequence(document("none"), source=True)
        self.assertEqual(expected, audit.structural_sequence(document("default")))
        self.assertNotEqual(expected, audit.structural_sequence(document("none")))
        self.assertNotEqual(expected, audit.structural_sequence(document("lines")))
        self.assertNotEqual(expected, audit.structural_sequence(document("default", 720)))

    def test_paragraph_order_is_still_checked(self) -> None:
        def document(*texts: str) -> bytes:
            body = "".join(f'<w:p><w:pPr><w:pStyle w:val="{text}"/></w:pPr></w:p>' for text in texts)
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:body>{body}</w:body></w:document>"
            ).encode()

        self.assertNotEqual(
            audit.structural_sequence(document("A", "B"), False),
            audit.structural_sequence(document("B", "A"), False),
        )

    def test_source_paragraph_properties_are_normalized_before_inline_markers(self) -> None:
        def paragraph(content: str) -> bytes:
            return f'<w:p xmlns:w="{audit.WORD[1:-1]}">{content}</w:p>'.encode()

        start = '<w:bookmarkStart w:id="1" w:name="boundary"/>'
        end = '<w:bookmarkEnd w:id="1"/>'
        props = '<w:pPr><w:jc w:val="left"/></w:pPr>'
        source = paragraph(start + props + end)
        expected = audit.structural_sequence(source, False, source=True)
        self.assertEqual(expected, audit.structural_sequence(paragraph(props + start + end), False))
        self.assertNotEqual(expected, audit.structural_sequence(source, False))
        self.assertNotEqual(expected, audit.structural_sequence(paragraph(props + end + start), False))

    def test_text_typed_beside_an_object_may_take_its_own_run(self) -> None:
        def document(runs: str) -> bytes:
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:body><w:p>{runs}</w:p></w:body></w:document>"
            ).encode()

        properties = '<w:rPr><w:noProof/><w:kern w:val="0"/></w:rPr>'
        text_box = f'<w:r>{properties}<w:pict/></w:r>'
        before = document(text_box)
        typed = document(text_box + f'<w:r>{properties}<w:t>Z</w:t></w:r>')
        self.assertNotEqual(audit.structural_sequence(before), audit.structural_sequence(typed))
        self.assertEqual(
            audit.structural_sequence(before),
            audit.structural_sequence(audit.without_run_typed_beside_object(typed, "Z")),
        )

    def test_typed_prefix_must_preserve_every_original_run(self) -> None:
        def document(runs: str):
            return audit.ET.fromstring(
                f'<w:document xmlns:w="{audit.WORD[1:-1]}"><w:body><w:p>'
                f'{runs}</w:p></w:body></w:document>'
            )

        bold = "<w:rPr><w:b/></w:rPr>"
        italic = "<w:rPr><w:i/></w:rPr>"
        picture = f"<w:r>{italic}<w:drawing/></w:r>"
        begin = f'<w:r>{italic}<w:fldChar w:fldCharType="begin"/></w:r>'
        end = '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
        result = f"<w:r>{italic}<w:t>4</w:t></w:r>"
        text = f"<w:r>{bold}<w:t>body</w:t></w:r>"
        for prefix, donor, other in (
            (picture, italic, bold),
            (begin + result + end, bold, italic),
            (begin + begin + result + end + result + end, bold, italic),
        ):
            original = prefix + text
            source = document(original)
            typed = f"<w:r>{donor}<w:t>Z</w:t></w:r>"
            exported = document(typed + original)
            self.assertTrue(audit.remove_leading_typed_run(source, exported, "Z"))
            self.assertEqual(audit.ET.tostring(exported), audit.ET.tostring(source))
            for wrong in (
                typed.replace(donor, other) + original,
                typed.replace("Z", "ZZ") + original,
                typed.replace("<w:t>", "<w:br/><w:t>") + original,
                typed + prefix + text.replace(bold, italic),
                typed + original.replace(italic, "", 1),
                typed + text,
                typed + typed + original,
                original + typed,
            ):
                self.assertFalse(audit.remove_leading_typed_run(source, document(wrong), "Z"))
        for plain in (text, begin + result, begin + end):
            self.assertFalse(audit.remove_leading_typed_run(document(plain), document(typed + plain), "Z"))

    def test_text_typed_after_an_anchored_box_leads_the_body_text(self) -> None:
        def document(typed: str, box_text: str = "Box") -> bytes:
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                "<w:body><w:p><w:r><w:drawing><w:txbxContent><w:p><w:r>"
                f"<w:t>{box_text}</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r>"
                f"<w:r><w:t>{typed}Host</w:t></w:r></w:p></w:body></w:document>"
            ).encode()

        before_body, before_boxes = audit.story_text_sequences(document(""))
        after_body, after_boxes = audit.story_text_sequences(document("Z"))
        self.assertEqual("".join(after_body), "Z" + "".join(before_body))
        self.assertEqual(after_boxes, before_boxes)
        # Text typed into the box's story is not the edit.
        _, typed_boxes = audit.story_text_sequences(document("", "ZBox"))
        self.assertNotEqual(typed_boxes, before_boxes)

    def test_a_new_run_beside_text_is_still_a_structural_change(self) -> None:
        def document(runs: str) -> bytes:
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:body><w:p>{runs}</w:p></w:body></w:document>"
            ).encode()

        properties = '<w:rPr><w:b/></w:rPr>'
        before = document(f'<w:r>{properties}<w:t>A</w:t></w:r>')
        split = document(f'<w:r>{properties}<w:t>A</w:t></w:r><w:r>{properties}<w:t>Z</w:t></w:r>')
        self.assertNotEqual(
            audit.structural_sequence(before),
            audit.structural_sequence(audit.without_run_typed_beside_object(split, "Z")),
        )

    def test_repeated_revision_ids_may_be_renumbered_but_unique_ones_must_stay(self) -> None:
        def document(*ids: str) -> bytes:
            body = "".join(f'<w:ins w:id="{value}" w:author="A"/>' for value in ids)
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:p>{body}</w:p></w:document>"
            ).encode()

        self.assertEqual(audit.revision_id_errors(document("0", "0", "5"), document("0", "6", "5")), [])
        self.assertEqual(
            audit.revision_id_errors(document("4", "5"), document("4", "9")),
            ["changed revision IDs"],
        )
        self.assertEqual(
            audit.revision_id_errors(document("0", "0"), document("0", "0")),
            ["repeated revision IDs"],
        )

    def test_only_the_new_text_only_tracked_edit_is_removed(self) -> None:
        def document(content: str) -> bytes:
            return (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                f"<w:body><w:p>{content}</w:p></w:body></w:document>"
            ).encode()

        original = '<w:ins w:id="4"><w:r><w:t>A</w:t></w:r></w:ins>'
        before = document(original)
        inserted = '<w:ins w:id="5" w:author="jade"><w:r><w:rPr><w:b/></w:rPr><w:t>Z</w:t></w:r></w:ins>'
        after = document(inserted + original)
        self.assertEqual(
            audit.structural_sequence(before),
            audit.structural_sequence(audit.without_new_tracked_insertion(before, after, "Z")),
        )
        for invalid in (
            inserted.replace('w:id="5"', 'w:id="4"'),
            inserted.replace(' w:id="5"', ''),
            inserted.replace('<w:t>Z</w:t>', '<w:t>ZA</w:t>'),
            inserted.replace('<w:t>Z</w:t>', '<w:t>Z</w:t><w:drawing/>'),
            inserted.replace('<w:t>Z</w:t>', '<w:delText>Z</w:delText>'),
        ):
            exported = document(invalid + original)
            self.assertEqual(audit.without_new_tracked_insertion(before, exported, "Z"), exported)
        extra = document(inserted + inserted.replace('w:id="5"', 'w:id="6"') + original)
        self.assertNotEqual(
            audit.structural_sequence(before),
            audit.structural_sequence(audit.without_new_tracked_insertion(before, extra, "Z")),
        )

    def test_shrunken_fixture_corpus_fails_before_export(self) -> None:
        original = audit.FIXTURES
        try:
            with tempfile.TemporaryDirectory() as directory:
                audit.FIXTURES = Path(directory)
                with self.assertRaisesRegex(SystemExit, "fixture corpus shrank"):
                    audit.main()
        finally:
            audit.FIXTURES = original

    def test_full_export_diagnostics_include_the_normalized_insertion(self) -> None:
        content_types = (
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '</Types>'
        )
        original = '<w:r><w:t>A</w:t></w:r>'
        insertion = '<w:ins w:id="5"><w:r w:rsidR="00000001"><w:t>Z</w:t></w:r></w:ins>'
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "source.docx"
            edited = Path(directory) / "edited.docx"
            for path, body in ((source, original), (edited, insertion + original + '<w:ins w:id="5"/>')):
                with ZipFile(path, "w") as package:
                    package.writestr("[Content_Types].xml", content_types)
                    package.writestr(
                        "word/document.xml",
                        f'<w:document xmlns:w="{audit.WORD[1:-1]}">'
                        f"<w:body><w:p>{body}</w:p></w:body></w:document>",
                    )
            self.assertEqual(audit.audit(source, edited), [
                "changed non-text document structure or attributes",
                "changed non-text document order outside run properties",
                "repeated revision IDs",
                "changed rsidR run attributes",
            ])

    def test_missing_internal_relationship_target_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            package_path = Path(directory) / "edited.docx"
            with ZipFile(package_path, "w") as package:
                package.writestr("word/document.xml", "<document/>")
                package.writestr(
                    "word/_rels/document.xml.rels",
                    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                    '<Relationship Id="rId1" Target="media/missing.png"/>'
                    '<Relationship Id="rId2" Target="https://example.com" TargetMode="External"/>'
                    '</Relationships>',
                )
            with ZipFile(package_path) as package:
                self.assertEqual(
                    audit.missing_relationship_targets(package),
                    ["word/_rels/document.xml.rels: missing internal target media/missing.png (word/media/missing.png)"],
                )

    def test_audit_accepts_copied_run_properties_from_source_normalization(self) -> None:
        def document(body: str) -> str:
            return (
                f'<w:document xmlns:w="{audit.WORD[1:-1]}">'
                f"<w:body><w:p>{body}</w:p></w:body></w:document>"
            )

        properties = "<w:rPr><w:i/></w:rPr>"
        source_body = f"<w:r>{properties}<w:t>A</w:t><w:drawing/><w:drawing/></w:r>"
        normalized_body = (
            f"<w:r>{properties}<w:t>A</w:t><w:drawing/></w:r>"
            f"<w:r>{properties}<w:drawing/></w:r>"
        )
        edited_body = normalized_body.replace("<w:t>A", "<w:t>ZA")
        content_types = (
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '</Types>'
        )
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "source.docx"
            edited = Path(directory) / "edited.docx"
            with ZipFile(source, "w") as package:
                package.writestr("[Content_Types].xml", content_types)
                package.writestr("word/document.xml", document(source_body))
            edited.with_suffix(".runs.xml").write_text(document(normalized_body), encoding="utf-8")
            for body, errors in (
                (edited_body, []),
                (
                    edited_body.replace("<w:i/>", "<w:b/>", 1),
                    ["changed non-text document structure or attributes"],
                ),
            ):
                with ZipFile(edited, "w") as package:
                    package.writestr("[Content_Types].xml", content_types)
                    package.writestr("word/document.xml", document(body))
                self.assertEqual(audit.audit(source, edited), errors)

    def test_missing_content_type_is_reported_in_source_and_export(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "source.docx"
            edited = Path(directory) / "edited.docx"
            declared = (
                '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
                '<Override PartName="/word/styles.xml" ContentType="application/xml"/>'
                '</Types>'
            )
            lost = declared.replace('<Override PartName="/word/styles.xml" ContentType="application/xml"/>', "")
            for path, content_types in ((source, declared), (edited, lost)):
                with ZipFile(path, "w") as package:
                    package.writestr("[Content_Types].xml", content_types)
                    package.writestr("word/styles.xml", "<styles/>")
            with ZipFile(source) as original, ZipFile(edited) as exported:
                self.assertEqual(audit.parts_without_content_type(original), set())
                self.assertEqual(audit.parts_without_content_type(exported), {"word/styles.xml"})
            self.assertIn("edited parts without content types", audit.audit(source, edited)[0])
            self.assertIn("source parts without content types", audit.audit(edited, source)[0])

    def test_duplicate_part_is_reported_before_comparing_content(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "duplicate.docx"
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                with ZipFile(path, "w") as package:
                    package.writestr("word/document.xml", "<document/>")
                    package.writestr("word/document.xml", "<different/>")
            self.assertIn("source duplicate parts", audit.audit(path, path)[0])

    def test_malformed_xml_is_reported_before_parsing_content_types(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "malformed.docx"
            with ZipFile(path, "w") as package:
                package.writestr("[Content_Types].xml", "<Types>")
            self.assertIn("source invalid XML in [Content_Types].xml", audit.audit(path, path)[0])


if __name__ == "__main__":
    unittest.main()
