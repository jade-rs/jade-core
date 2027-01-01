//! An indent, a ruby or a multilevel list set in the editor reads the same when the saved file
//! opens again.

use jade_docx_editor::commands::adjust_paragraph_indent::{
    AdjustParagraphIndentCommand, IndentDirection, IndentTarget,
};
use jade_docx_editor::commands::apply_multilevel_list::ApplyMultilevelListCommand;
use jade_docx_editor::commands::set_paragraph_indent::SetParagraphIndentCommand;
use jade_docx_editor::commands::set_ruby::SetRubyCommand;
use jade_docx_editor::commands::Command;
use jade_docx_headless_api::HeadlessRuby;
use jade_docx_reader::numbering::MultilevelListPreset;
use jade_docx_reader::word_platform::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};

mod common;
use common::Session;

const STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="Item"><w:name w:val="Item"/><w:pPr><w:ind w:left="525" w:leftChars="100" w:hanging="315" w:hangingChars="150"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Points"><w:name w:val="Points"/><w:pPr><w:ind w:left="525" w:hanging="315"/></w:pPr></w:style>"#;
const BODY: &str = r#"<w:p><w:pPr><w:pStyle w:val="Item"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Points"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p>"#;

fn open() -> Session {
    Session::new(common::load(&common::styled_package(BODY, STYLES)))
}

fn points(left: Option<f32>, first: Option<f32>, hanging: Option<f32>) -> Box<dyn Command> {
    Box::new(SetParagraphIndentCommand::new(
        0, 2, left, None, first, hanging,
    ))
}

#[test]
fn an_indent_holds_over_the_character_indent_of_the_style() {
    let before = word_layout_platform();
    for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
        set_word_layout_platform(platform);
        let edits: Vec<Box<dyn Command>> = vec![
            points(Some(90.0), Some(0.0), None),
            points(Some(90.0), None, None),
            points(None, Some(12.0), None),
            points(None, None, Some(12.0)),
            Box::new(SetParagraphIndentCommand::clearing_special_indent(0, 2)),
            Box::new(AdjustParagraphIndentCommand::with_target(
                0,
                2,
                IndentDirection::Increase,
                IndentTarget::Hanging,
            )),
            Box::new(AdjustParagraphIndentCommand::with_target(
                0,
                2,
                IndentDirection::Decrease,
                IndentTarget::Start,
            )),
        ];
        for (edit, command) in edits.into_iter().enumerate() {
            let mut session = open();
            let opened = session.xml();
            session.run(command);
            let reopened = session.reopened();
            for paragraph in 0..3 {
                let indent = |document: &jade_docx_editor::word_document::WordDocument| {
                    document
                        .paragraph(paragraph)
                        .and_then(|paragraph| paragraph.properties.as_ref()?.indent.clone())
                        .unwrap_or_default()
                };
                assert_eq!(
                    indent(&session.document),
                    indent(&reopened),
                    "{platform:?} edit {edit} paragraph {paragraph}: {}",
                    session.xml()
                );
            }
            if edit == 0 {
                assert!(session.xml().contains(r#"w:leftChars="0""#));
            }
            session.undo();
            assert_eq!(session.xml(), opened);
        }
    }
    set_word_layout_platform(before);
}

#[test]
fn a_ruby_has_the_size_and_height_the_file_gets() {
    for (size, raise) in [(None, None), (Some(6.0), Some(12.0))] {
        let mut session = open();
        session.run(Box::new(SetRubyCommand::new(
            2,
            0,
            5,
            Some(HeadlessRuby {
                text: "るび".to_string(),
                size,
                raise,
                ..HeadlessRuby::default()
            }),
        )));
        let ruby = |document: &jade_docx_editor::word_document::WordDocument| {
            let ruby = document
                .paragraph(2)
                .unwrap()
                .runs
                .iter()
                .find_map(|run| run.properties.as_ref()?.ruby.as_deref().cloned());
            let ruby = ruby.expect("ruby");
            (ruby.size_pt, ruby.raise_half_points, ruby.align)
        };
        let live = ruby(&session.document);
        assert!(live.0.is_some() && live.1.is_some());
        assert_eq!(live, ruby(&session.reopened()), "{}", session.xml());
    }
}

#[test]
fn a_multilevel_list_has_the_tabs_the_file_gets() {
    for preset in [
        MultilevelListPreset::DecimalHierarchy,
        MultilevelListPreset::BulletHierarchy,
    ] {
        let mut session = open();
        session.run(Box::new(ApplyMultilevelListCommand::new(0, 1, preset, 1)));
        let tabs = |document: &jade_docx_editor::word_document::WordDocument| {
            let id = document.paragraph(0).unwrap().properties.as_ref().unwrap();
            let id = id.numbering.as_ref().unwrap().id.clone().unwrap();
            let part = document.numbering_part.as_ref().unwrap();
            let instance = &part.numbering_instances[&id];
            part.abstract_nums[&instance.abstract_num_id]
                .levels
                .iter()
                .map(|level| level.paragraph_props.as_ref().unwrap().tabs.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(tabs(&session.document), tabs(&session.reopened()));
    }
}
