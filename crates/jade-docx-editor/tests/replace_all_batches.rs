//! Replacements grouped into one step are applied a paragraph at a time. The
//! document, the caret, undo and redo are those of the same replacements
//! applied one by one.
mod common;

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_selection::SelectionRange;

struct Outcome {
    before: String,
    replaced: String,
    selection: Option<SelectionRange>,
    undone_selection: Option<SelectionRange>,
    undone: String,
    redone: String,
    steps: usize,
}

fn run(bytes: &[u8], commands: &[HeadlessCommand], grouped: bool) -> Outcome {
    let mut document = common::load(bytes);
    // Parses the round-trip XML, as the first edit would.
    document.ensure_roundtrip_xml().unwrap();
    let before = common::document_xml(&document);
    let mut executor = CommandExecutor::new();
    if grouped {
        executor.begin_group();
    }
    let mut selection = apply_headless_commands_with_executor_to_document(
        &mut document,
        &mut executor,
        None,
        &HeadlessEditRequest {
            commands: commands.to_vec(),
        },
    )
    .unwrap();
    if grouped {
        executor.end_group();
    }
    let replaced = common::document_xml(&document);
    let after = selection;
    let steps = executor.undo_depth();
    let mut ctx = CommandContext::new(&mut document, &mut selection);
    while executor.undo(&mut ctx).unwrap() {}
    let undone_selection = *ctx.selection;
    let undone = common::document_xml(ctx.document);
    while executor.redo(&mut ctx).unwrap() {}
    let redone = common::document_xml(ctx.document);
    Outcome {
        before,
        replaced,
        selection: after,
        undone_selection,
        undone,
        redone,
        steps,
    }
}

/// One replacement for each place `query` is in the runs' text, last first.
fn replacements(document: &WordDocument, query: &str, text: &str) -> Vec<HeadlessCommand> {
    let mut commands = Vec::new();
    for index in (0..document.paragraph_count()).rev() {
        let Some(paragraph) = document.paragraph(index) else {
            continue;
        };
        let content: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
        let places: Vec<usize> = content.match_indices(query).map(|(at, _)| at).collect();
        commands.extend(
            places
                .into_iter()
                .rev()
                .map(|at| HeadlessCommand::ReplaceRange {
                    start_paragraph: index,
                    start_offset: at,
                    end_paragraph: index,
                    end_offset: at + query.len(),
                    text: text.to_string(),
                }),
        );
    }
    commands
}

fn paragraphs(xml: &str) -> impl Iterator<Item = &str> {
    xml.split_inclusive("</w:p>")
}

fn assert_same(bytes: &[u8], query: &str, text: &str) -> usize {
    let commands = replacements(&common::load(bytes), query, text);
    assert!(commands.len() > 1, "{query} is there more than once");
    let single = run(bytes, &commands, false);
    let grouped = run(bytes, &commands, true);
    let label = format!("{query} -> {text}");
    for (grouped, single) in paragraphs(&grouped.replaced).zip(paragraphs(&single.replaced)) {
        assert_eq!(grouped, single, "{label}: replaced");
    }
    assert!(grouped.replaced == single.replaced, "{label}: replaced");
    assert_eq!(grouped.selection, single.selection, "{label}: caret");
    assert!(grouped.undone == grouped.before, "{label}: undone");
    // The undo history is limited: of many single steps the first are lost.
    if single.undone == single.before {
        assert_eq!(
            grouped.undone_selection, single.undone_selection,
            "{label}: selection after undo"
        );
    }
    assert!(grouped.redone == grouped.replaced, "{label}: redone");
    let changed = grouped.replaced != grouped.before;
    assert_eq!(grouped.steps, usize::from(changed), "{label}: undo steps");
    commands.len()
}

const BODY: &str = concat!(
    // Matches at both ends, next to each other and across runs.
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>aba</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>b</w:t></w:r>"#,
    r#"<w:r><w:t>abxxa</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r></w:p>"#,
    // A paragraph of nothing but matches.
    r#"<w:p><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>ababab</w:t></w:r></w:p>"#,
    // A tab, a line break and a hyperlink.
    r#"<w:p><w:r><w:t>ab</w:t><w:tab/><w:t>ab</w:t><w:br/><w:t>ab</w:t></w:r>"#,
    r#"<w:hyperlink w:anchor="x"><w:r><w:t>ab link ab</w:t></w:r></w:hyperlink></w:p>"#,
    // A field, a commented range and a recorded insertion.
    r#"<w:p><w:r><w:t xml:space="preserve">ab </w:t></w:r><w:fldSimple w:instr=" AUTHOR "><w:r><w:t>ab</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> ab</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> AUTHOR </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>ab ab</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>ab</w:t></w:r></w:p>"#,
    r#"<w:p><w:commentRangeStart w:id="1"/><w:r><w:t>ab ab</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:t xml:space="preserve"> ab</w:t></w:r></w:p>"#,
    r#"<w:p><w:ins w:id="7" w:author="A"><w:r><w:t>ab ab</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> ab</w:t></w:r></w:p>"#,
    // A bookmark between matches, and a table.
    r#"<w:p><w:r><w:t>ab</w:t></w:r><w:bookmarkStart w:id="3" w:name="m"/><w:r><w:t>ab</w:t></w:r><w:bookmarkEnd w:id="3"/><w:r><w:t>ab</w:t></w:r></w:p>"#,
    r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>ab ab</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
);

#[test]
fn grouped_replacements_leave_what_single_ones_do() {
    let bytes = common::package(BODY, &[]);
    for text in ["X", "abc", "cab", "aXb", "a", "", "ab", "長い文字列"] {
        assert_same(&bytes, "ab", text);
    }
    assert_same(&bytes, "b", "Q");
}

#[test]
fn grouped_replacements_leave_what_single_ones_do_in_a_long_document() {
    let bytes = include_bytes!("../../../public/fixtures/yokohama.docx");
    assert!(assert_same(bytes, "横浜", "ヨコハマ") > 100);
}

#[test]
fn a_bad_offset_in_a_group_is_refused() {
    let bytes = common::package("<w:p><w:r><w:t>日本 日本</w:t></w:r></w:p>", &[]);
    let mut document = common::load(&bytes);
    let mut executor = CommandExecutor::new();
    executor.begin_group();
    let replace = |start_offset, end_offset| HeadlessCommand::ReplaceRange {
        start_paragraph: 0,
        start_offset,
        end_paragraph: 0,
        end_offset,
        text: "X".into(),
    };
    let error = apply_headless_commands_with_executor_to_document(
        &mut document,
        &mut executor,
        None,
        &HeadlessEditRequest {
            commands: vec![replace(7, 13), replace(1, 3)],
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("inside a character"), "{error}");
}
