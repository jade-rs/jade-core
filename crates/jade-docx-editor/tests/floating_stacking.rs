//! #1346: Word stacks floating objects by `relativeHeight` (DrawingML) or
//! `z-index` (VML), and puts each new one in front. The VML-only shapes of an
//! older document count when finding the front; a negative `z-index` puts a
//! shape behind the text, in a stack apart from those in front of it; new ink
//! goes in front; a pasted object's VML copy stacks where its anchor does;
//! Arrange restacks a VML shape itself, not the `v:shapetype` before it, and
//! a DrawingML object's VML copy with it; and Arrange sorts an object without
//! a height where the writer saves it.

mod common;

use common::Session;
use jade_docx_editor::commands::format_image::ImageLayoutPreset;
use jade_docx_editor::commands::format_text_box::{FormatTextBoxCommand, TextBoxFormatSpec};
use jade_docx_editor::commands::paste_object::PasteObjectCommand;
use jade_docx_editor::commands::set_ink_annotations::SetInkAnnotationsCommand;
use jade_docx_editor::commands::set_ink_drawings::SetInkDrawingsCommand;
use jade_docx_editor::commands::Command;
use jade_docx_editor::word::objects::{body_objects, stacking_index, Arrange, WordObjects};
use jade_docx_editor::word::{CellLayout, WordSession};
use jade_docx_editor::word_document::ink_drawing::InkDrawingSpec;
use jade_docx_editor::word_document::{
    FloatingObjectKind, FloatingObjectTarget, InkAnnotationInfo, WordDocument,
};
use jade_docx_headless_api::{HeadlessCommand, HeadlessShapeKind};
use jade_docx_reader::inkml::{InkBrush, InkTool, InkTrace};
use jade_selection::{SelectionRange, TextPosition};

const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const V: &str = "urn:schemas-microsoft-com:vml";
/// What Word adds to a behind-text shape's `z-index` for its height.
const BEHIND: i64 = 503_316_480;

impl WordSession for Session {
    fn word_document(&self) -> &WordDocument {
        &self.document
    }
    fn selection_range(&self) -> Option<SelectionRange> {
        self.selection
    }
    fn set_selection_range(&mut self, range: Option<SelectionRange>) {
        self.selection = range;
    }
    fn apply_command(&mut self, command: HeadlessCommand, keep: bool) -> Result<(), String> {
        self.apply_commands(vec![command], keep)
    }
    fn apply_commands(
        &mut self,
        commands: Vec<HeadlessCommand>,
        _keep: bool,
    ) -> Result<(), String> {
        jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document(
            &mut self.document,
            &mut self.executor,
            self.selection,
            &jade_docx_headless_api::HeadlessEditRequest { commands },
        )
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }
    fn execute_command(&mut self, command: Box<dyn Command>, keep: bool) -> Result<(), String> {
        let before = self.selection;
        self.try_run(command)?;
        if keep {
            self.selection = before;
        }
        Ok(())
    }
    fn cell_id_for_paragraph(&self, _paragraph: usize) -> Option<usize> {
        None
    }
    fn cell_layout(&self, _cell_id: usize) -> Option<&CellLayout> {
        None
    }
    fn cell_layouts(&self) -> &[CellLayout] {
        &[]
    }
    fn table_order_for(&self, _table_id: usize) -> Option<usize> {
        None
    }
    fn hyperlink_regions(&self) -> Vec<jade_docx_editor::canvas_renderer::HyperlinkRegion> {
        Vec::new()
    }
    fn select_cells(&mut self, _anchor_cell: usize, _focus_cell: usize) -> Result<(), String> {
        Err("no tables in this session".into())
    }
}

/// The `v:shapetype` Word writes before a text box's `v:shape` in the same
/// `w:pict`.
const SHAPETYPE: &str = r##"<v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/><v:path gradientshapeok="t" o:connecttype="rect"/></v:shapetype>"##;

fn vml_shape(name: &str, z_index: Option<i64>) -> String {
    vml_shape_with(name, z_index, "")
}

/// A VML-only text box, as Word writes one: its `v:shapetype` first.
fn typed_vml_shape(name: &str, z_index: Option<i64>) -> String {
    vml_shape_with(name, z_index, SHAPETYPE)
}

fn vml_shape_with(name: &str, z_index: Option<i64>, shapetype: &str) -> String {
    let z_index = z_index.map(|z| format!(";z-index:{z}")).unwrap_or_default();
    format!(
        r##"<w:r><w:pict>{shapetype}<v:shape xmlns:v="{V}" id="{name}" type="#_x0000_t202" style="position:absolute;margin-left:0;margin-top:0;width:72pt;height:36pt{z_index}"><v:textbox><w:txbxContent><w:p><w:r><w:t>{name}</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"##
    )
}

fn wps_box(name: &str, id: u32) -> String {
    format!(
        r#"<wp:docPr id="{id}" name="{name}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>{name}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic>"#
    )
}

fn anchor(name: &str, id: u32, height: u32, behind: bool) -> String {
    format!(
        r#"<wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{height}" behindDoc="{}" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/>{}</wp:anchor>"#,
        u8::from(behind),
        wps_box(name, id)
    )
}

/// A text box as Word 2010+ saves one, its VML copy at the matching
/// `z-index` after the `v:shapetype` it draws from.
fn alternate_box(name: &str, id: u32, height: u32, behind: bool) -> String {
    let z_index = i64::from(height) - if behind { BEHIND } else { 0 };
    format!(
        r##"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing>{}</w:drawing></mc:Choice><mc:Fallback><w:pict>{SHAPETYPE}<v:shape xmlns:v="{V}" id="{name}" type="#_x0000_t202" style="position:absolute;margin-left:0;margin-top:0;width:72pt;height:36pt;z-index:{z_index}"><v:textbox><w:txbxContent><w:p><w:r><w:t>{name}</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"##,
        anchor(name, id, height, behind)
    )
}

fn inline_box(name: &str, id: u32) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{}</wp:inline></w:drawing></w:r>"#,
        wps_box(name, id)
    )
}

/// One object a paragraph, in this order:
/// 0. a VML-only text box at `z-index:251665408`;
/// 1. a VML-only shape behind the text at `z-index:-251646976`, which is
///    `relativeHeight` 251669504: the top of the stack behind the text,
///    higher than any object in front of it, which does not lift where a
///    new one in front goes;
/// 2. a text box with its VML copy at 251660288;
/// 3. one behind the text at 251661312;
/// 4. an inline text box;
/// 5. a VML-only shape without a `z-index`;
/// 6. a text box with no VML copy, low at 1024;
/// 7. an empty paragraph to paste into.
fn seed() -> Vec<u8> {
    let paragraph = |object: String| format!("<w:p><w:r><w:t>Host</w:t></w:r>{object}</w:p>");
    let body = [
        paragraph(vml_shape("VmlFront", Some(251_665_408))),
        paragraph(vml_shape("VmlBehind", Some(-251_646_976))),
        paragraph(alternate_box("AltBox", 2, 251_660_288, false)),
        paragraph(alternate_box("AltBehind", 3, 251_661_312, true)),
        paragraph(inline_box("InlineBox", 4)),
        paragraph(vml_shape("VmlNoZ", None)),
        paragraph(format!(
            "<w:r><w:drawing>{}</w:drawing></w:r>",
            anchor("LowBox", 6, 1024, false)
        )),
        "<w:p/>".to_string(),
    ]
    .concat();
    common::package(&body, &[])
}

/// The highest object in front of the text: `VmlFront`.
const FRONT: u32 = 251_665_408;
/// The highest object behind the text: `VmlBehind`.
const BEHIND_FRONT: u32 = 251_669_504;
const STEP: u32 = 1_024;

/// The model's paragraph for body paragraph `index`.
fn surface(document: &WordDocument, index: usize) -> usize {
    (0..document.paragraph_count())
        .filter(|&surface| document.is_body_paragraph_surface(surface))
        .nth(index)
        .unwrap()
}

/// The object in body paragraph `index`.
fn target(document: &WordDocument, index: usize) -> FloatingObjectTarget {
    let paragraph_index = surface(document, index);
    let paragraph = document.paragraph(paragraph_index).unwrap();
    let (run_index, run) = paragraph
        .runs
        .iter()
        .enumerate()
        .rev()
        .find(|(_, run)| run.image.is_some() || run.text_box.is_some())
        .expect("an object");
    FloatingObjectTarget {
        paragraph_index,
        run_index,
        kind: if run.image.is_some() {
            FloatingObjectKind::Image
        } else {
            FloatingObjectKind::TextBox
        },
    }
}

fn relative_height(document: &WordDocument, index: usize) -> Option<u32> {
    let target = target(document, index);
    let run = &document.paragraph(target.paragraph_index).unwrap().runs[target.run_index];
    run.text_box
        .as_ref()
        .map(|text_box| &text_box.layout)
        .or_else(|| run.image.as_ref().map(|image| &image.layout))
        .unwrap()
        .relative_height
}

/// How a saved object stacks: its anchor's `relativeHeight` and whether it
/// is behind the text, and its VML copy's `z-index`, if it has one.
#[derive(Clone, Debug, PartialEq)]
struct Stacked {
    height: Option<u32>,
    behind: bool,
    z_index: Option<i64>,
}

fn z_index(style: &str) -> Option<i64> {
    style
        .split(';')
        .find_map(|part| part.trim().strip_prefix("z-index:"))
        .and_then(|value| value.trim().parse().ok())
}

/// A VML shape right inside a `w:pict`, not the `v:shapetype` it draws
/// from.
fn is_vml_shape(node: roxmltree::Node) -> bool {
    node.tag_name().namespace() == Some(V)
        && !node.has_tag_name((V, "shapetype"))
        && node
            .parent()
            .is_some_and(|parent| parent.has_tag_name((W, "pict")))
}

/// Every saved floating object, in document order, as `(name, how it
/// stacks)`: a DrawingML one by its `docPr` name, a VML-only one by its id.
fn stacked(bytes: &[u8]) -> Vec<(String, Stacked)> {
    let xml = common::part(bytes, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let body = parsed
        .descendants()
        .find(|node| node.has_tag_name((W, "body")))
        .unwrap();
    let mut found = Vec::new();
    let in_fallback = |node: roxmltree::Node| {
        node.ancestors()
            .any(|ancestor| ancestor.has_tag_name((MC, "Fallback")))
    };
    for node in body.descendants() {
        // A fallback's own anchor (ink's picture) is the object again.
        if node.has_tag_name((WP, "anchor")) && !in_fallback(node) {
            let name = node
                .children()
                .find(|child| child.has_tag_name((WP, "docPr")))
                .and_then(|doc_pr| doc_pr.attribute("name"))
                .unwrap_or_default()
                .to_string();
            let fallback = node
                .ancestors()
                .find(|ancestor| ancestor.has_tag_name((MC, "AlternateContent")))
                .and_then(|alternate| {
                    alternate
                        .children()
                        .find(|child| child.has_tag_name((MC, "Fallback")))
                })
                .and_then(|fallback| {
                    fallback
                        .descendants()
                        .find(|shape| is_vml_shape(*shape))
                        .and_then(|shape| shape.attribute("style"))
                        .and_then(z_index)
                });
            found.push((
                name,
                Stacked {
                    height: node
                        .attribute("relativeHeight")
                        .and_then(|h| h.parse().ok()),
                    behind: node.attribute("behindDoc") == Some("1"),
                    z_index: fallback,
                },
            ));
        } else if is_vml_shape(node)
            && !in_fallback(node)
            && !node
                .ancestors()
                .any(|ancestor| ancestor.has_tag_name((W, "txbxContent")))
        {
            found.push((
                node.attribute("id").unwrap_or_default().to_string(),
                Stacked {
                    height: None,
                    behind: false,
                    z_index: node.attribute("style").and_then(z_index),
                },
            ));
        }
    }
    found
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

/// The objects saved in `after` that `before` does not have, as saved.
fn added(before: &[u8], after: &[u8]) -> Vec<(String, Stacked)> {
    let mut added = stacked(after);
    for object in stacked(before) {
        if let Some(at) = added.iter().position(|candidate| *candidate == object) {
            added.remove(at);
        }
    }
    added
}

/// Every VML copy stacks where its DrawingML anchor does.
fn assert_copies_agree(bytes: &[u8], context: &str) {
    for (name, stacked) in stacked(bytes) {
        if let (Some(height), Some(z_index)) = (stacked.height, stacked.z_index) {
            let expected = i64::from(height) - if stacked.behind { BEHIND } else { 0 };
            assert_eq!(z_index, expected, "{context}: {name}'s VML copy");
        }
    }
}

/// Runs `edit`, then checks the saved package reopens the same and that
/// undo and redo give it back byte for byte. Returns the objects added.
fn edit(session: &mut Session, edit: impl FnOnce(&mut Session)) -> Vec<(String, Stacked)> {
    let before = export(&session.document);
    edit(session);
    let after = export(&session.document);
    assert_copies_agree(&after, "edited");
    let reopened = export(&common::load(&after));
    assert_eq!(stacked(&reopened), stacked(&after), "reopened");
    session.undo();
    let undone = export(&session.document);
    assert!(undone == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
    added(&before, &after)
}

#[test]
fn vml_shapes_are_read_at_their_z_index() {
    let document = common::load(&seed());
    assert_eq!(relative_height(&document, 0), Some(251_665_408));
    // Behind the text: z-index -251646976 is relativeHeight 251669504.
    assert_eq!(relative_height(&document, 1), Some(BEHIND_FRONT));
    let behind: Vec<_> = body_objects(&document)
        .iter()
        .map(|object| object.behind_text)
        .collect();
    assert_eq!(
        behind,
        [false, true, false, true, false, false, false],
        "VmlFront, VmlBehind, AltBox, AltBehind, InlineBox, VmlNoZ, LowBox"
    );
    assert_eq!(relative_height(&document, 5), None);
    // Saved as they were.
    let saved = stacked(&export(&document));
    assert_eq!(saved, stacked(&seed()));
    assert_copies_agree(&seed(), "seed");
}

#[test]
fn a_shape_goes_in_front_of_vml_only_shapes() {
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| {
        let paragraph = surface(&session.document, 7);
        session
            .apply_command(
                HeadlessCommand::InsertShape {
                    paragraph,
                    offset: 0,
                    shape: HeadlessShapeKind::Rectangle,
                    width_px: 40.0,
                    height_px: 40.0,
                    fill_color: None,
                    border_color: None,
                    border_width_px: 1.0,
                    text: String::new(),
                },
                false,
            )
            .unwrap();
    });
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].1.height, Some(FRONT + STEP), "{added:?}");
}

fn stroke(points: &[(f64, f64)]) -> InkTrace {
    InkTrace {
        points: points.to_vec(),
        brush: InkBrush {
            tool: InkTool::Pen,
            color: "#E71224".into(),
            width_px: 3.78,
            height_px: 3.78,
            ..Default::default()
        },
    }
}

#[test]
fn new_ink_goes_in_front() {
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| {
        let paragraph_index = surface(&session.document, 7);
        session.run(Box::new(SetInkDrawingsCommand::new(vec![
            InkDrawingSpec::New {
                paragraph_index,
                traces: vec![stroke(&[(100.0, 120.0), (160.0, 150.0)])],
            },
            InkDrawingSpec::New {
                paragraph_index,
                traces: vec![stroke(&[(300.0, 220.0), (360.0, 250.0)])],
            },
        ])));
    });
    let heights: Vec<_> = added.iter().map(|(_, stacked)| stacked.height).collect();
    assert_eq!(
        heights,
        [Some(FRONT + STEP), Some(FRONT + 2 * STEP)],
        "{added:?}"
    );
}

#[test]
fn new_ink_annotations_go_in_front() {
    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| {
        let paragraph_index = surface(&session.document, 7);
        let annotation = |id: &str| InkAnnotationInfo {
            id: id.into(),
            paragraph_index,
            data_uri: PNG.into(),
            width_px: 20.0,
            height_px: 20.0,
            offset_x_px: 0.0,
            offset_y_px: 0.0,
            payload: None,
        };
        session.run(Box::new(SetInkAnnotationsCommand::new(vec![
            annotation("a"),
            annotation("b"),
        ])));
    });
    let heights: Vec<_> = added.iter().map(|(_, stacked)| stacked.height).collect();
    assert_eq!(
        heights,
        [Some(FRONT + STEP), Some(FRONT + 2 * STEP)],
        "{added:?}"
    );
}

#[test]
fn a_text_box_taken_out_of_line_goes_in_front() {
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| {
        let target = target(&session.document, 4);
        session.run(Box::new(FormatTextBoxCommand::new(
            target,
            TextBoxFormatSpec {
                layout: Some(ImageLayoutPreset::Square),
                ..Default::default()
            },
        )));
    });
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].0, "InlineBox");
    assert_eq!(added[0].1.height, Some(FRONT + STEP), "{added:?}");
}

fn paste(session: &mut Session, source: usize) {
    let clip = session
        .document
        .copy_object(target(&session.document, source))
        .unwrap();
    let paragraph = surface(&session.document, 7);
    let range = SelectionRange::collapsed(TextPosition::new(paragraph, 0));
    session.run(Box::new(PasteObjectCommand::new(range, clip)));
}

/// Two pastes in a row stack one on the other, each copy's VML at its
/// anchor's height.
#[test]
fn pasted_text_boxes_and_their_vml_copies_go_in_front() {
    let mut session = Session::new(common::load(&seed()));
    let first = edit(&mut session, |session| paste(session, 2));
    let second = edit(&mut session, |session| paste(session, 2));
    for (added, height) in [(&first, FRONT + STEP), (&second, FRONT + 2 * STEP)] {
        assert_eq!(added.len(), 1, "{added:?}");
        let stacked = &added[0].1;
        assert_eq!(stacked.height, Some(height), "{added:?}");
        assert_eq!(stacked.z_index, Some(i64::from(height)), "{added:?}");
    }
}

#[test]
fn a_pasted_behind_text_box_keeps_its_vml_copy_behind() {
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| paste(session, 3));
    assert_eq!(added.len(), 1, "{added:?}");
    let stacked = &added[0].1;
    // At the top of the stack behind the text.
    assert!(stacked.behind);
    assert_eq!(stacked.height, Some(BEHIND_FRONT + STEP));
    assert_eq!(
        stacked.z_index,
        Some(i64::from(BEHIND_FRONT + STEP) - BEHIND)
    );
}

/// Arrange after a paste sends the copy to the back, restacking every other
/// object, the VML-only shapes too, and no VML copy is left stacked where its
/// object no longer is.
#[test]
fn arrange_after_a_paste_restacks_the_copy() {
    let mut session = Session::new(common::load(&seed()));
    paste(&mut session, 2);
    let pasted = target(&session.document, 7);
    edit(&mut session, |session| {
        session.arrange_object(pasted, Arrange::ToBack).unwrap();
    });
    assert_eq!(stacking_index(&session.document, pasted), Some(0));
    let saved_bytes = export(&session.document);
    let reopened = common::load(&saved_bytes);
    for index in [0, 1, 5] {
        let height = relative_height(&session.document, index).expect("restacked");
        assert_eq!(
            relative_height(&reopened, index),
            Some(height),
            "VML shape {index}"
        );
    }
    // The behind-text VML shape stays behind the text.
    let vml_behind = stacked(&saved_bytes)
        .into_iter()
        .find(|(name, _)| name == "VmlBehind")
        .unwrap();
    assert!(vml_behind.1.z_index.unwrap() < 0, "{vml_behind:?}");
    let saved = stacked(&saved_bytes);
    let lowest = saved
        .iter()
        .filter_map(|(_, stacked)| stacked.height)
        .min()
        .unwrap();
    let pasted_height = saved
        .iter()
        .filter(|(name, _)| name == "AltBox")
        .filter_map(|(_, stacked)| stacked.height)
        .min()
        .unwrap();
    assert_eq!(pasted_height, lowest, "{saved:?}");
}

/// An object without a height stacks where the writer saves it, at
/// 251659264, not below one at 1024.
#[test]
fn arrange_sorts_an_object_without_a_height_at_the_base() {
    let session = Session::new(common::load(&seed()));
    let no_height = target(&session.document, 5);
    let low = target(&session.document, 6);
    assert!(
        stacking_index(&session.document, low) < stacking_index(&session.document, no_height),
        "{:?} {:?}",
        stacking_index(&session.document, low),
        stacking_index(&session.document, no_height)
    );
}

/// Arrange restacks a VML-only shape Word wrote with its `v:shapetype`
/// first: the shape's own `z-index` changes, so the document reopens in the
/// new order, and the shape behind the text stays behind it.
#[test]
fn arrange_restacks_a_vml_shape_after_its_shapetype() {
    let paragraph = |object: String| format!("<w:p><w:r><w:t>Host</w:t></w:r>{object}</w:p>");
    let body = [
        paragraph(typed_vml_shape("A", Some(251_665_408))),
        paragraph(typed_vml_shape("B", Some(-251_646_976))),
        paragraph(typed_vml_shape("C", Some(251_670_528))),
        paragraph(typed_vml_shape("D", None)),
    ]
    .concat();
    let mut session = Session::new(common::load(&common::package(&body, &[])));
    let c = target(&session.document, 2);
    edit(&mut session, |session| {
        session.arrange_object(c, Arrange::ToBack).unwrap();
    });
    assert_eq!(stacking_index(&session.document, c), Some(0));
    let saved = export(&session.document);
    let reopened = common::load(&saved);
    for index in 0..4 {
        let target = target(&session.document, index);
        assert_eq!(
            stacking_index(&reopened, target),
            stacking_index(&session.document, target),
            "shape {index}"
        );
        assert_eq!(
            relative_height(&reopened, index),
            relative_height(&session.document, index),
            "shape {index}"
        );
    }
    // The shapetypes keep no z-index; each shape has its own.
    let xml = common::part(&saved, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    for shapetype in parsed
        .descendants()
        .filter(|node| node.has_tag_name((V, "shapetype")))
    {
        assert!(shapetype.attribute("style").is_none(), "{xml}");
    }
    let z_indexes: Vec<_> = stacked(&saved)
        .into_iter()
        .map(|(name, stacked)| (name, stacked.z_index))
        .collect();
    let height = |index| i64::from(relative_height(&session.document, index).unwrap());
    assert_eq!(
        z_indexes,
        [
            ("A".to_string(), Some(height(0))),
            ("B".to_string(), Some(height(1) - BEHIND)),
            ("C".to_string(), Some(height(2))),
            ("D".to_string(), Some(height(3))),
        ]
    );
    assert!(body_objects(&reopened)[1].behind_text);
}

/// A negative `z-index` puts a VML shape behind the text, as Word draws it,
/// saved back as it was; and one at `z-index:-1`, read as 503316479, does
/// not lift a new object in front of the text above the highest one there.
#[test]
fn a_negative_z_index_is_behind_the_text_in_its_own_stack() {
    let paragraph = |object: String| format!("<w:p><w:r><w:t>Host</w:t></w:r>{object}</w:p>");
    let body = [
        paragraph(vml_shape("Front", Some(251_665_408))),
        paragraph(vml_shape("MinusOne", Some(-1))),
        paragraph(typed_vml_shape("Behind", Some(-251_646_976))),
        "<w:p/>".to_string(),
    ]
    .concat();
    let bytes = common::package(&body, &[]);
    let document = common::load(&bytes);
    let behind: Vec<_> = body_objects(&document)
        .iter()
        .map(|object| (object.z_order, object.behind_text))
        .collect();
    assert_eq!(
        behind,
        [
            (251_665_408, false),
            (503_316_479, true),
            (251_669_504, true)
        ]
    );
    // Saved as it was: nothing new written for the VML shapes.
    let body_of = |bytes: &[u8]| {
        let xml = common::part(bytes, "word/document.xml");
        xml[xml.find("<w:body>").unwrap()..].to_string()
    };
    assert_eq!(body_of(&export(&document)), body_of(&bytes));

    let mut session = Session::new(document);
    let added = edit(&mut session, |session| {
        let paragraph = surface(&session.document, 3);
        session
            .apply_command(
                HeadlessCommand::InsertShape {
                    paragraph,
                    offset: 0,
                    shape: HeadlessShapeKind::Rectangle,
                    width_px: 40.0,
                    height_px: 40.0,
                    fill_color: None,
                    border_color: None,
                    border_width_px: 1.0,
                    text: String::new(),
                },
                false,
            )
            .unwrap();
    });
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].1.height, Some(251_665_408 + STEP), "{added:?}");
    assert!(!added[0].1.behind, "{added:?}");
}

/// Arrange moves a DrawingML object's VML copy with its anchor, in front of
/// the text and behind it.
#[test]
fn arrange_restacks_the_vml_copy_too() {
    let mut session = Session::new(common::load(&seed()));
    for (index, arrange) in [(2, Arrange::ToFront), (3, Arrange::ToBack)] {
        let object = target(&session.document, index);
        edit(&mut session, |session| {
            session.arrange_object(object, arrange).unwrap();
        });
        let name = ["AltBox", "AltBehind"][index - 2];
        let saved = stacked(&export(&session.document));
        let (_, copy) = saved.iter().find(|(found, _)| found == name).unwrap();
        let height = relative_height(&session.document, index).unwrap();
        assert_eq!(copy.height, Some(height), "{saved:?}");
        let expected = i64::from(height) - if copy.behind { BEHIND } else { 0 };
        assert_eq!(copy.z_index, Some(expected), "{name}: {saved:?}");
    }
}

#[test]
fn arranging_a_vml_shape_keeps_the_type_definition_unmodified() {
    let drawing = vml_shape("Typed", Some(FRONT.into())).replacen(
        "<w:pict>",
        &format!(r#"<w:pict><v:shapetype xmlns:v="{V}" id="_x0000_t202"/>"#),
        1,
    );
    let seed = common::package(
        &format!(
            "<w:p>{drawing}</w:p><w:p>{}</w:p>",
            alternate_box("Other", 2, 251_660_288, false)
        ),
        &[],
    );
    let mut session = Session::new(common::load(&seed));
    let original = export(&session.document);
    let object = target(&session.document, 0);
    session.arrange_object(object, Arrange::ToBack).unwrap();
    let after = export(&session.document);
    let xml = common::part(&after, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let definition = parsed
        .descendants()
        .find(|node| node.has_tag_name((V, "shapetype")))
        .unwrap();
    assert_eq!(definition.attribute("style"), None);
    let reopened = common::load(&after);
    let height = relative_height(&session.document, 0).unwrap();
    assert_ne!(height, FRONT);
    assert_eq!(relative_height(&reopened, 0), Some(height));
    session.undo();
    assert_eq!(
        common::part(&export(&session.document), "word/document.xml"),
        common::part(&original, "word/document.xml")
    );
    session.redo();
    assert_eq!(
        common::part(&export(&session.document), "word/document.xml"),
        xml
    );
}

#[test]
fn pasting_a_floating_box_sets_the_vml_z_index_when_it_was_missing() {
    let drawing =
        alternate_box("Fallback", 2, 251_660_288, false).replace(";z-index:251660288", "");
    let body = format!("<w:p>{drawing}</w:p>{}", "<w:p/>".repeat(7));
    let mut session = Session::new(common::load(&common::package(&body, &[])));
    paste(&mut session, 0);
    let saved = stacked(&export(&session.document));
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].1.z_index, None);
    let pasted = &saved[1].1;
    assert_eq!(pasted.z_index, pasted.height.map(i64::from));
}

#[test]
fn pasted_floating_boxes_have_a_distinct_front_when_the_old_height_is_saturated() {
    let low = alternate_box("Low", 1, FRONT, false);
    let high = alternate_box("High", 2, u32::MAX, false);
    let behind = alternate_box("Behind", 3, BEHIND_FRONT, true);
    let body = format!(
        "<w:p>{low}</w:p><w:p>{high}</w:p><w:p>{behind}</w:p>{}",
        "<w:p/>".repeat(5)
    );
    let source = common::package(&body, &[]);
    let mut session = Session::new(common::load(&source));
    edit(&mut session, |session| paste(session, 1));
    let objects = stacked(&export(&session.document));
    assert_eq!(objects.len(), 4, "{objects:?}");
    let heights = [0, 1, 3].map(|index| objects[index].1.height.unwrap());
    assert!(
        heights.windows(2).all(|pair| pair[0] < pair[1]),
        "{objects:?}"
    );
    assert_eq!(objects[2], stacked(&source)[2]);
    let added = edit(&mut session, |session| paste(session, 1));
    assert_eq!(added.len(), 1, "{added:?}");
    assert!(added[0].1.height.unwrap() > heights[2], "{added:?}");
}

#[test]
fn paste_compacts_the_behind_text_layer_with_negative_vml_z_indexes() {
    let front = alternate_box("Front", 1, FRONT, false);
    let low = vml_shape("VmlBehind", Some(-3072));
    let high = alternate_box("Behind", 2, BEHIND as u32 - 1, true);
    let body = format!(
        "<w:p>{front}</w:p><w:p>{low}</w:p><w:p>{high}</w:p>{}",
        "<w:p/>".repeat(5)
    );
    let source = common::package(&body, &[]);
    let mut session = Session::new(common::load(&source));
    edit(&mut session, |session| paste(session, 2));
    let objects = stacked(&export(&session.document));
    assert_eq!(objects[0], stacked(&source)[0]);
    let z_indexes = [1, 2, 3].map(|index| objects[index].1.z_index.unwrap());
    assert!(z_indexes[0] < z_indexes[1] && z_indexes[1] < z_indexes[2]);
    assert!(z_indexes[2] < 0, "{objects:?}");
    assert_eq!(
        relative_height(&session.document, 1),
        Some((z_indexes[0] + BEHIND) as u32)
    );
}

#[test]
fn ink_batches_reserve_room_for_all_drawings_before_allocating_the_first() {
    let high = alternate_box("High", 1, BEHIND as u32 - 2 * STEP, false);
    let body = format!("<w:p>{high}</w:p>{}", "<w:p/>".repeat(7));
    let mut session = Session::new(common::load(&common::package(&body, &[])));
    edit(&mut session, |session| {
        let paragraph_index = surface(&session.document, 7);
        session.run(Box::new(SetInkDrawingsCommand::new(vec![
            InkDrawingSpec::New {
                paragraph_index,
                traces: vec![stroke(&[(100.0, 120.0), (160.0, 150.0)])],
            },
            InkDrawingSpec::New {
                paragraph_index,
                traces: vec![stroke(&[(300.0, 220.0), (360.0, 250.0)])],
            },
        ])));
    });
    let objects = stacked(&export(&session.document));
    assert_eq!(objects.len(), 3, "{objects:?}");
    let heights = [0, 1, 2].map(|index| objects[index].1.height.unwrap());
    assert!(
        heights[0] < heights[1] && heights[1] < heights[2] && heights[2] < BEHIND as u32,
        "{objects:?}"
    );
}

#[test]
fn format_to_floating_can_compact_and_undo_the_stack() {
    let high = alternate_box("High", 1, u32::MAX, false);
    let inline = inline_box("Inline", 2);
    let body = format!("<w:p>{high}</w:p><w:p>{inline}</w:p>");
    let mut session = Session::new(common::load(&common::package(&body, &[])));
    edit(&mut session, |session| {
        session.run(Box::new(FormatTextBoxCommand::new(
            target(&session.document, 1),
            TextBoxFormatSpec {
                layout: Some(ImageLayoutPreset::Square),
                ..Default::default()
            },
        )));
    });
    let high = relative_height(&session.document, 0).unwrap();
    let formatted = relative_height(&session.document, 1).unwrap();
    assert!(high < formatted && formatted < BEHIND as u32);
}

#[test]
fn compaction_updates_a_note_anchor_in_its_own_part() {
    let low = alternate_box("Body", 1, FRONT, false);
    let body = format!("<w:p>{low}</w:p>{}", "<w:p/>".repeat(7));
    let mut document = common::load(&common::package(&body, &[]));
    document.insert_footnote_at(0, 0, "Note").unwrap();
    let original = export(&document);
    let part = "word/footnotes.xml";
    let xml = common::part(&original, part);
    let note_box = alternate_box("NoteBox", 2, u32::MAX, false).replacen(
        "<w:r>",
        &format!("<w:r {}>", common::NAMESPACES),
        1,
    );
    let edited = xml.replacen(
        "Note</w:t></w:r>",
        &format!("Note</w:t></w:r>{note_box}"),
        1,
    );
    assert_ne!(edited, xml);
    let mut source = jade_opc::OpcPackage::open(&original).unwrap();
    source.replace(part, edited.into_bytes());
    let mut session = Session::new(common::load(&source.write().unwrap()));
    edit(&mut session, |session| paste(session, 0));
    let saved = export(&session.document);
    let xml = common::part(&saved, part);
    let notes = roxmltree::Document::parse(&xml).unwrap();
    let height: u32 = notes
        .descendants()
        .find(|node| node.has_tag_name((WP, "anchor")))
        .and_then(|node| node.attribute("relativeHeight"))
        .unwrap()
        .parse()
        .unwrap();
    let body_stack = stacked(&saved);
    assert!(
        body_stack[0].1.height.unwrap() < height && height < body_stack[1].1.height.unwrap(),
        "{xml}"
    );
    let shape = notes
        .descendants()
        .find(|node| is_vml_shape(*node))
        .unwrap();
    assert_eq!(
        shape.attribute("style").and_then(z_index),
        Some(i64::from(height))
    );
}

#[test]
fn a_pasted_vml_only_box_gains_its_own_z_index() {
    let mut session = Session::new(common::load(&seed()));
    let added = edit(&mut session, |session| paste(session, 0));
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].1.height, None);
    assert_eq!(added[0].1.z_index, Some(i64::from(FRONT + STEP)));
}

#[test]
fn stack_compaction_keeps_both_drawings_in_a_mixed_run_ordered() {
    let picture = |name: &str, id: u32, height: u32| {
        common::floating_picture(name, "", "")
            .trim_start_matches("<w:r>")
            .trim_end_matches("</w:r>")
            .replace("251659264", &height.to_string())
            .replace("id=\"1\"", &format!("id=\"{id}\""))
    };
    for (first, second, text) in [
        (FRONT, u32::MAX, "CD"),
        (u32::MAX, FRONT, "CD"),
        (u32::MAX, FRONT, ""),
        (FRONT + 2 * STEP, FRONT, "CD"),
    ] {
        let one = picture("First", 11, first);
        let two = picture("Second", 12, second);
        let source = alternate_box("Copy source", 3, FRONT - 2 * STEP, false);
        let body = format!(
            "<w:p><w:r>{one}<w:t>{text}</w:t>{two}</w:r></w:p><w:p>{source}</w:p>{}",
            "<w:p/>".repeat(6)
        );
        let package = common::package(&body, &[("p.png", common::png())]);
        let mut session = Session::new(common::load(&package));
        let before = stacked(&export(&session.document));
        assert_eq!(before[0].1.height, Some(first));
        assert_eq!(before[1].1.height, Some(second));
        edit(&mut session, |session| paste(session, 1));
        let objects = stacked(&export(&session.document));
        let [new_first, new_second, pasted] =
            [0, 1, 3].map(|index| objects[index].1.height.unwrap());
        assert_eq!(
            new_first.cmp(&new_second),
            first.cmp(&second),
            "{objects:?}"
        );
        assert!(
            new_first.max(new_second) < pasted && pasted < BEHIND as u32,
            "{objects:?}"
        );
        assert_eq!(relative_height(&session.document, 0), Some(new_second));
    }
}

#[test]
fn a_legacy_shape_retained_only_in_xml_still_gets_a_stack_rank() {
    let drawing = common::floating_picture("Drawing", "", "")
        .trim_start_matches("<w:r>")
        .trim_end_matches("</w:r>")
        .to_owned();
    let vml = vml_shape("Legacy", Some(BEHIND - 1));
    let vml = vml.trim_start_matches("<w:r>").trim_end_matches("</w:r>");
    let source = alternate_box("Copy source", 3, FRONT - 2 * STEP, false);
    let body = format!(
        "<w:p><w:r>{drawing}<w:t>CD</w:t>{vml}</w:r></w:p><w:p>{source}</w:p>{}",
        "<w:p/>".repeat(6)
    );
    let mut session = Session::new(common::load(&common::package(
        &body,
        &[("p.png", common::png())],
    )));
    let before = stacked(&export(&session.document));
    assert_eq!(before[1].1.z_index, Some(BEHIND - 1));
    edit(&mut session, |session| paste(session, 1));
    let objects = stacked(&export(&session.document));
    let new_drawing = i64::from(objects[0].1.height.unwrap());
    let new_legacy = objects[1].1.z_index.unwrap();
    let pasted = i64::from(objects[3].1.height.unwrap());
    assert!(
        new_drawing < new_legacy && new_legacy < pasted && pasted < BEHIND,
        "{objects:?}"
    );
}

#[test]
fn a_pict_with_two_vml_shapes_keeps_both_stack_ranks() {
    let low = i64::from(FRONT);
    let high = BEHIND - 1;
    for (first, second) in [(low, high), (high, low)] {
        let first_shape = vml_shape("VML first", Some(first));
        let second_shape = vml_shape("VML second", Some(second));
        let pict = format!(
            "{}{}",
            first_shape.strip_suffix("</w:pict></w:r>").unwrap(),
            second_shape.strip_prefix("<w:r><w:pict>").unwrap(),
        );
        let source = alternate_box("Copy source", 3, FRONT - 2 * STEP, false);
        let body = format!("<w:p>{pict}</w:p><w:p>{source}</w:p>{}", "<w:p/>".repeat(6));
        let mut session = Session::new(common::load(&common::package(&body, &[])));
        let original = stacked(&export(&session.document));
        assert_eq!(original[0].1.z_index, Some(first));
        assert_eq!(original[1].1.z_index, Some(second));

        edit(&mut session, |session| paste(session, 1));
        let objects = stacked(&export(&session.document));
        let new_first = objects[0].1.z_index.unwrap();
        let new_second = objects[1].1.z_index.unwrap();
        let pasted = i64::from(objects[3].1.height.unwrap());
        assert_eq!(
            new_first.cmp(&new_second),
            first.cmp(&second),
            "{objects:?}"
        );
        assert!(
            new_first.max(new_second) < pasted && pasted < BEHIND,
            "{objects:?}"
        );
    }
}

#[test]
fn compaction_updates_a_drawingml_fallback_with_its_choice() {
    let picture = |name| {
        common::floating_picture(name, "", "")
            .trim_start_matches("<w:r>")
            .trim_end_matches("</w:r>")
            .replace("251659264", &u32::MAX.to_string())
    };
    let choice = picture("Primary");
    let fallback = picture("Fallback").replace("id=\"1\"", "id=\"2\"");
    let source = alternate_box("Copy source", 3, FRONT - STEP, false);
    let body = format!(
        "<w:p><w:r><mc:AlternateContent><mc:Choice Requires=\"wps\">{choice}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent></w:r></w:p><w:p>{source}</w:p>{}",
        "<w:p/>".repeat(6),
    );
    let package = common::package(&body, &[("p.png", common::png())]);
    let mut session = Session::new(common::load(&package));
    edit(&mut session, |session| paste(session, 1));

    let bytes = export(&session.document);
    let xml = common::part(&bytes, "word/document.xml");
    let xml = roxmltree::Document::parse(&xml).unwrap();
    let anchor = |name| {
        xml.descendants()
            .find(|node| node.has_tag_name((WP, "docPr")) && node.attribute("name") == Some(name))
            .and_then(|node| node.parent())
            .and_then(|node| node.attribute("relativeHeight"))
            .unwrap()
            .parse::<u32>()
            .unwrap()
    };
    assert_eq!(anchor("Primary"), anchor("Fallback"));
    assert!(anchor("Primary") < BEHIND as u32);
}
