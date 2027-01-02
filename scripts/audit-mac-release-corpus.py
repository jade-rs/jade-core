#!/usr/bin/env python3
"""Audit one-character DOCX edits across the repository fixture corpus.

Run from the repository root: python3 scripts/audit-mac-release-corpus.py
The Rust example performs the actual editor command and writes fresh outputs.
This check detects package-part loss, opaque payload changes, and unexpected
changes to visible, deleted, or field-instruction text. It cannot establish
Word rendering fidelity or equivalence of all non-text XML.
"""

from __future__ import annotations

from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import posixpath
import subprocess
import tempfile
from urllib.parse import unquote, urlsplit
import xml.etree.ElementTree as ET
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "public/fixtures"
MINIMUM_FIXTURE_COUNT = 114
WORD = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
XML = "{http://www.w3.org/XML/1998/namespace}"
GFXDATA = "{urn:schemas-microsoft-com:office:office}gfxdata"
# CT_OnOff: an existing element without w:val means true. An absent
# element remains distinct (it inherits formatting); false must stay false.
BOOLEAN_TAGS = {WORD + name for name in ("strike", "outline", "b", "i", "bCs", "iCs")}
BOOLEAN_VALUES = {"1": "true", "on": "true", "yes": "true", "0": "false", "off": "false", "no": "false"}
# Property containers whose children the export writes in ECMA-376 sequence
# order (jade-core/crates/jade-docx-reader/src/docx_xml/schema.rs). An export may move a
# source's out-of-order property into place; it must not add, drop or change one.
PROPERTY_CONTAINERS = {
    WORD + name
    for name in (
        "pPr", "sectPr", "tblPr", "trPr", "tcPr", "tblPrEx", "pBdr", "pgBorders",
        "tblBorders", "tcBorders", "tblCellMar", "tcMar", "numPr", "footnotePr",
        "endnotePr",
    )
}
# Revision elements whose `w:id` Word requires to be unique. A source that
# repeats one is renumbered on export, so their ids are compared separately.
REVISION_ELEMENTS = {
    WORD + name
    for name in (
        "ins", "del", "moveFrom", "moveTo", "rPrChange", "pPrChange", "sectPrChange",
        "tblPrChange", "trPrChange", "tcPrChange", "tblGridChange", "tblPrExChange",
        "numberingChange", "cellIns", "cellDel", "cellMerge",
    )
}
RELATIONSHIP = "{http://schemas.openxmlformats.org/package/2006/relationships}Relationship"
CONTENT_TYPE = "{http://schemas.openxmlformats.org/package/2006/content-types}"


def document_root(document: bytes | ET.Element) -> ET.Element:
    return ET.fromstring(document) if isinstance(document, bytes) else document


def text_sequence(root: ET.Element, tag: str) -> list[str]:
    return [
        element.text or "" if element.get(XML + "space") == "preserve"
        else (element.text or "").strip(" \t\r\n")
        for element in root.iter(WORD + tag)
    ]


def story_text_sequences(document: bytes | ET.Element) -> tuple[list[str], list[str]]:
    """`w:t` text outside text boxes, and inside them, each in document order.

    The edit types at the start of the first paragraph's text. A box anchored
    before that text keeps its own story where it was, so the typed character
    leads the body's text, not the box's.
    """
    body: list[str] = []
    boxes: list[str] = []

    def visit(element: ET.Element, in_box: bool) -> None:
        if element.tag == WORD + "t":
            text = element.text or ""
            if element.get(XML + "space") != "preserve":
                text = text.strip(" \t\r\n")
            (boxes if in_box else body).append(text)
        for child in element:
            visit(child, in_box or element.tag == WORD + "txbxContent")

    visit(document_root(document), False)
    return body, boxes


def marker_sequence(root: ET.Element, tag: str) -> list[tuple[tuple[str, str], ...]]:
    return [
        tuple(sorted(element.attrib.items()))
        for element in root.iter(WORD + tag)
    ]


def structural_sequence(
    document: bytes | ET.Element, include_run_properties: bool = True, *, source: bool = False
) -> list[tuple[str, tuple[tuple[str, str], ...]]]:
    """Non-text elements with their attributes, in document order.

    `include_run_properties=False` is the order check: it skips run properties
    and compares the children of a property container (`PROPERTY_CONTAINERS`)
    as a set, since the export puts them in schema order. Revision ids are left
    out; `revision_id_errors` checks them. A source's legacy inactive grid
    must be written with the standard value.
    """

    def visit(element: ET.Element, sequence: list[tuple[str, tuple[tuple[str, str], ...]]]) -> None:
        if element.tag == WORD + "rPr" and not include_run_properties:
            return
        if element.tag in (WORD + "r", WORD + "t"):
            pass
        elif (
            element.tag == WORD + "rPr"
            and not element.attrib
            and not len(element)
            and not (element.text or "").strip()
        ):
            pass
        else:
            attributes = []
            for name, value in element.attrib.items():
                if name == GFXDATA:
                    value = "".join(value.split())
                elif element.tag in BOOLEAN_TAGS and name == WORD + "val":
                    value = BOOLEAN_VALUES.get(value, value)
                elif element.tag in REVISION_ELEMENTS and name == WORD + "id":
                    continue
                elif source and element.tag == WORD + "docGrid" and name == WORD + "type" and value == "none":
                    value = "default"
                attributes.append((name, value))
            if element.tag in BOOLEAN_TAGS and WORD + "val" not in element.attrib:
                attributes.append((WORD + "val", "true"))
            sequence.append((element.tag, tuple(sorted(attributes))))
        children = iter(element)
        if source and not include_run_properties and element.tag == WORD + "p":
            # The exporter places paragraph properties before all inline content.
            # Preserve the relative order of every other paragraph child.
            children = iter(sorted(children, key=lambda child: child.tag != WORD + "pPr"))
        if not include_run_properties and element.tag in PROPERTY_CONTAINERS:
            child_sequences = []
            for child in children:
                child_sequence = []
                visit(child, child_sequence)
                child_sequences.append(child_sequence)
            child_sequences.sort()
            for child_sequence in child_sequences:
                sequence.extend(child_sequence)
        else:
            for child in children:
                visit(child, sequence)

    sequence = []
    visit(document_root(document), sequence)
    return sequence


# What a run holds besides text: typed beside one of these, text takes a run of
# its own rather than sharing the object's, as Word does.
OBJECT_TAGS = {
    WORD + "drawing", WORD + "pict", WORD + "object", WORD + "footnoteReference",
    WORD + "endnoteReference", WORD + "footnoteRef", WORD + "endnoteRef",
    "{http://schemas.openxmlformats.org/markup-compatibility/2006}AlternateContent",
    "{http://schemas.openxmlformats.org/officeDocument/2006/math}oMath",
}


def without_run_typed_beside_object(xml: bytes, typed: str) -> bytes:
    root = ET.fromstring(xml)
    return ET.tostring(root) if remove_run_typed_beside_object(root, typed) else xml


def remove_run_typed_beside_object(root: ET.Element, typed: str) -> bool:
    """Remove the one run that holds exactly `typed` right after a run
    holding an object, the run the edit may add; any other new run is still
    a structural change."""
    for parent in root.iter():
        children = list(parent)
        for previous, run in zip(children, children[1:]):
            if run.tag != WORD + "r" or previous.tag != WORD + "r":
                continue
            content = [child for child in run if child.tag != WORD + "rPr"]
            holds_typed = (
                len(content) == 1 and content[0].tag == WORD + "t" and content[0].text == typed
            )
            if holds_typed and any(element.tag in OBJECT_TAGS for element in previous.iter()):
                parent.remove(run)
                return True
    return False


def remove_leading_typed_run(before: ET.Element, after: ET.Element, typed: str) -> bool:
    """An edit at offset zero can precede a drawing or the start of a field.

    Only the standalone new text may duplicate formatting. Compare the original
    runs individually so the extra copy cannot hide a lost or restyled run.
    """
    def leading_runs(document):
        paragraph = document.find(f"{WORD}body/{WORD}p")
        if paragraph is None:
            return []
        return [child for child in paragraph if child.tag != WORD + "pPr"]

    def properties(run):
        prop = run.find(WORD + "rPr")
        return ET.tostring(prop) if prop is not None else None

    source = leading_runs(before)
    result = leading_runs(after)
    if not source or len(result) != len(source) + 1:
        return False
    new = result[0]
    if (new.tag != WORD + "r" or new.attrib or len(new) != 2
            or new[0].tag != WORD + "rPr" or new[1].tag != WORD + "t"
            or new[1].attrib or len(new[1]) or new[1].text != typed):
        return False

    first = source[0]
    if first.find(WORD + "drawing") is not None:
        # Inline pictures keep their own run at the front of the source.
        donor = first
    elif first.find(f"{WORD}fldChar[@{WORD}fldCharType='begin']") is not None:
        # A field's cached result and its instruction are not ordinary text.
        # The insertion takes the properties of the first text after the field.
        depth = 0
        for donor in source:
            marker = donor.find(WORD + "fldChar")
            if marker is not None:
                kind = marker.get(WORD + "fldCharType")
                depth += (kind == "begin") - (kind == "end")
                if depth < 0:
                    return False
            elif depth == 0:
                if donor.find(WORD + "t") is None:
                    return False
                break
        else:
            return False
    else:
        return False

    if properties(new) != properties(donor):
        return False
    for original, exported in zip(source, result[1:]):
        if (original.tag != WORD + "r" or exported.tag != WORD + "r"
                or properties(original) != properties(exported)
                or [child.tag for child in original] != [child.tag for child in exported]):
            return False
    after.find(f"{WORD}body/{WORD}p").remove(new)
    return True


def without_new_tracked_insertion(before: bytes, after: bytes, typed: str) -> bytes:
    source = ET.fromstring(before)
    root = ET.fromstring(after)
    return ET.tostring(root) if remove_new_tracked_insertion(source, root, typed) else after


def remove_new_tracked_insertion(before: ET.Element, after: ET.Element, typed: str) -> bool:
    """Remove only the new text-only insertion produced by the audited edit.

    Existing revision IDs, other text and embedded objects remain subject to
    the structural check. Revision ID uniqueness is checked on the full export.
    """
    source_ids = {
        element.get(WORD + "id")
        for element in before.iter()
        if element.tag in REVISION_ELEMENTS
    }
    for parent in after.iter():
        for insertion in list(parent):
            if (
                insertion.tag != WORD + "ins"
                or insertion.get(WORD + "id") is None
                or insertion.get(WORD + "id") in source_ids
            ):
                continue
            runs = list(insertion)
            if len(runs) != 1 or runs[0].tag != WORD + "r":
                continue
            content = [child for child in runs[0] if child.tag != WORD + "rPr"]
            if len(content) == 1 and content[0].tag == WORD + "t" and content[0].text == typed:
                parent.remove(insertion)
                return True
    return False


def revision_id_errors(before: bytes | ET.Element, after: bytes | ET.Element) -> list[str]:
    """Revision ids must survive an edit, except that a source which repeats
    one gets the repeats renumbered, and every id in the export is unique."""

    def ids(document: bytes | ET.Element) -> list[tuple[str, str]]:
        return [
            (element.tag, element.attrib[WORD + "id"])
            for element in document_root(document).iter()
            if element.tag in REVISION_ELEMENTS and WORD + "id" in element.attrib
        ]

    failures = []
    source = ids(before)
    repeats = Counter(value for _, value in source)
    unique = Counter(entry for entry in source if repeats[entry[1]] == 1)
    exported = ids(after)
    if unique - Counter(exported):
        failures.append("changed revision IDs")
    if any(count > 1 for count in Counter(value for _, value in exported).values()):
        failures.append("repeated revision IDs")
    return failures


def attribute_sequence(root: ET.Element, attribute: str) -> list[str]:
    return [
        element.attrib[WORD + attribute]
        for element in root.iter()
        if WORD + attribute in element.attrib
    ]


def missing_relationship_targets(package: ZipFile) -> list[str]:
    parts = set(package.namelist())
    missing = []
    for rels_part in sorted(part for part in parts if part.endswith(".rels")):
        if rels_part == "_rels/.rels":
            source_dir = ""
            source_part = ""
        else:
            parent, marker, filename = rels_part.rpartition("/_rels/")
            if not marker:
                continue
            source_dir = parent
            source_part = posixpath.join(parent, filename.removesuffix(".rels"))
        for relationship in ET.fromstring(package.read(rels_part)).iter(RELATIONSHIP):
            if relationship.get("TargetMode") == "External":
                continue
            target = relationship.get("Target", "")
            uri = urlsplit(target)
            if uri.scheme or uri.netloc:
                missing.append(f"{rels_part}: internal target has a URI scheme: {target}")
                continue
            if not uri.path:
                resolved = source_part
            elif uri.path.startswith("/"):
                resolved = posixpath.normpath(unquote(uri.path).lstrip("/"))
            else:
                resolved = posixpath.normpath(posixpath.join(source_dir, unquote(uri.path)))
            if resolved == ".." or resolved.startswith("../") or resolved not in parts:
                missing.append(f"{rels_part}: missing internal target {target} ({resolved})")
    return missing


def parts_without_content_type(package: ZipFile) -> set[str]:
    parts = {name for name in package.namelist() if not name.endswith("/")}
    if "[Content_Types].xml" not in parts:
        return parts
    root = ET.fromstring(package.read("[Content_Types].xml"))
    defaults = {
        element.get("Extension", "").lower()
        for element in root.iter(CONTENT_TYPE + "Default")
    }
    overrides = {
        element.get("PartName", "").lstrip("/")
        for element in root.iter(CONTENT_TYPE + "Override")
    }
    return {
        name
        for name in parts - {"[Content_Types].xml"}
        if name not in overrides and name.rpartition(".")[-1].lower() not in defaults
    }


def validate_package_structure(package: ZipFile, label: str) -> tuple[list[str], ET.Element | None]:
    names = package.namelist()
    errors = []
    document = None
    if duplicates := sorted(name for name, count in Counter(names).items() if count > 1):
        errors.append(f"{label} duplicate parts: {duplicates}")
    for name in sorted(set(names)):
        if name.endswith((".xml", ".rels")) or name == "[Content_Types].xml":
            try:
                if name == "word/document.xml":
                    document = ET.fromstring(package.read(name))
                else:
                    ET.fromstring(package.read(name))
            except ET.ParseError as error:
                errors.append(f"{label} invalid XML in {name}: {error}")
    return errors, document


def audit(source: Path, exported: Path) -> list[str]:
    failures = []
    with ZipFile(source) as original, ZipFile(exported) as edited:
        source_errors, before = validate_package_structure(original, "source")
        edited_errors, after = validate_package_structure(edited, "edited")
        if source_errors or edited_errors:
            return source_errors + edited_errors
        failures.extend(missing_relationship_targets(edited))
        if untyped_source := parts_without_content_type(original):
            failures.append(f"source parts without content types: {sorted(untyped_source)}")
        if untyped_edited := parts_without_content_type(edited):
            failures.append(f"edited parts without content types: {sorted(untyped_edited)}")
        original_parts = set(original.namelist())
        edited_parts = set(edited.namelist())
        if missing := original_parts - edited_parts:
            failures.append(f"lost parts: {sorted(missing)}")
        for part in sorted(original_parts & edited_parts):
            if not (part.endswith(".xml") or part.endswith(".rels") or part == "[Content_Types].xml"):
                if original.read(part) != edited.read(part):
                    failures.append(f"changed opaque part: {part}")
        if before is not None and after is not None:
            for tag in ("delText", "instrText"):
                if text_sequence(before, tag) != text_sequence(after, tag):
                    failures.append(f"changed {tag}")
            before_body, before_boxes = story_text_sequences(before)
            after_body, after_boxes = story_text_sequences(after)
            if "".join(after_body) != "Z" + "".join(before_body) or after_boxes != before_boxes:
                failures.append("ordinary text differs from the one-character edit")
            for tag in ("cr", "br", "tab", "ptab", "softHyphen", "noBreakHyphen"):
                if marker_sequence(before, tag) != marker_sequence(after, tag):
                    failures.append(f"changed {tag} marker sequence or attributes")
            full_export_errors = revision_id_errors(before, after)
            for attribute in ("rsidR", "rsidRPr", "rsidDel"):
                if attribute_sequence(before, attribute) != attribute_sequence(after, attribute):
                    full_export_errors.append(f"changed {attribute} run attributes")
            remove_new_tracked_insertion(before, after, "Z")
            if not remove_leading_typed_run(before, after, "Z"):
                remove_run_typed_beside_object(after, "Z")
            exported_structure = Counter(structural_sequence(after))
            if Counter(structural_sequence(before, source=True)) != exported_structure:
                # The reader copies run properties when it splits drawing runs
                # or lifts text alternatives. Check the exact normalized source
                # in addition to the original; all other checks use the original.
                normalized = exported.with_suffix(".runs.xml")
                if (
                    not normalized.is_file()
                    or Counter(structural_sequence(ET.parse(normalized).getroot(), source=True))
                    != exported_structure
                ):
                    failures.append("changed non-text document structure or attributes")
            if structural_sequence(before, False, source=True) != structural_sequence(after, False):
                failures.append("changed non-text document order outside run properties")
            failures.extend(full_export_errors)
    return failures


def main() -> None:
    fixtures = sorted(FIXTURES.glob("*.docx"))
    if len(fixtures) < MINIMUM_FIXTURE_COUNT:
        raise SystemExit(
            f"fixture corpus shrank: found {len(fixtures)} DOCX files, expected at least {MINIMUM_FIXTURE_COUNT}"
        )
    with tempfile.TemporaryDirectory(prefix="jade-mac-release-audit-") as directory:
        output = Path(directory)
        subprocess.run(
            ["cargo", "run", "-p", "jade-docx-editor", "--example", "mac_release_roundtrip", "--", str(output)],
            cwd=ROOT,
            check=True,
        )
        generated = {path.name for path in output.glob("*.docx")}
        expected = {path.name for path in fixtures}
        failures = [f"missing edited fixture: {name}" for name in sorted(expected - generated)]
        failures += [f"unexpected edited fixture: {name}" for name in sorted(generated - expected)]
        audited = [fixture for fixture in fixtures if fixture.name in generated]
        with ProcessPoolExecutor() as pool:
            found = pool.map(audit, audited, [output / fixture.name for fixture in audited], chunksize=32)
            for fixture, problems in zip(audited, found, strict=True):
                failures.extend(f"{fixture.name}: {problem}" for problem in problems)
    if failures:
        raise SystemExit("\n".join(failures))
    print(f"PASS: {len(fixtures)} edited DOCX fixtures preserved package parts, content type coverage, internal relationship targets, opaque payloads, deleted text, field instructions, break/tab marker sequences and attributes, non-text structure and attributes, order outside run and property containers, unique revision IDs, run revision IDs, and expected ordinary text")


if __name__ == "__main__":
    main()
