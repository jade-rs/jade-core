//! 相互参照: a REF, PAGEREF or NOTEREF field at the caret pointing at a
//! heading, a bookmark, a footnote or endnote, or a caption (図, 表, 数式
//! and the labels a document adds), as text, page number or number, linked
//! to its target or not (ECMA-376 Part 1 §17.16.5.45, .47, .53).

use crate::word_document::{
    CrossReferenceForm, CrossReferenceKind, CrossReferenceTarget, CrossReferenceTargetType,
};
use jade_selection::{SelectionRange, TextPosition};

use super::edit_document;
use super::toc::WordToc;
use crate::word::{Position, WordSession};

/// 参照する項目.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceType {
    /// 番号付きの項目.
    NumberedItem,
    Heading,
    Bookmark,
    Footnote,
    Endnote,
    /// Captions with this label.
    Caption(String),
}

/// 相互参照の文字列.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceText {
    /// 見出し文字列, ブックマークの文字列, 図表番号全体.
    Text,
    /// ページ番号.
    Page,
    /// 脚注番号, 番号とラベルのみ.
    Number,
    /// 説明文のみ.
    CaptionText,
    /// 段落番号, 見出し番号.
    ParagraphNumber,
    /// 段落番号 (内容を含まない).
    ParagraphNumberAlone,
    /// 段落番号 (全文脈).
    FullParagraphNumber,
    /// 上/下.
    Position,
}

impl ReferenceType {
    /// The texts Word offers for the type, the first being its default.
    pub fn texts(&self) -> &'static [ReferenceText] {
        match self {
            ReferenceType::NumberedItem => &[
                ReferenceText::ParagraphNumber,
                ReferenceText::ParagraphNumberAlone,
                ReferenceText::FullParagraphNumber,
                ReferenceText::Text,
                ReferenceText::Page,
                ReferenceText::Position,
            ],
            ReferenceType::Heading | ReferenceType::Bookmark => &[
                ReferenceText::Text,
                ReferenceText::Page,
                ReferenceText::ParagraphNumber,
                ReferenceText::ParagraphNumberAlone,
                ReferenceText::FullParagraphNumber,
                ReferenceText::Position,
            ],
            ReferenceType::Footnote | ReferenceType::Endnote => &[
                ReferenceText::Number,
                ReferenceText::Page,
                ReferenceText::Position,
            ],
            ReferenceType::Caption(_) => &[
                ReferenceText::Text,
                ReferenceText::Number,
                ReferenceText::CaptionText,
                ReferenceText::Page,
                ReferenceText::Position,
            ],
        }
    }

    /// The i18n key of a text for this type.
    pub fn text_key(&self, text: ReferenceText) -> &'static str {
        match (self, text) {
            (ReferenceType::NumberedItem, ReferenceText::Text) => "xref.text.paragraph",
            (ReferenceType::Heading, ReferenceText::Text) => "xref.text.heading",
            (ReferenceType::Bookmark, ReferenceText::Text) => "xref.text.bookmark",
            (ReferenceType::Caption(_), ReferenceText::Text) => "xref.text.caption",
            (ReferenceType::Caption(_), ReferenceText::Number) => "xref.text.label_number",
            (ReferenceType::Footnote, ReferenceText::Number) => "xref.text.footnote",
            (ReferenceType::Endnote, ReferenceText::Number) => "xref.text.endnote",
            (_, ReferenceText::Page) => "xref.text.page",
            (_, ReferenceText::CaptionText) => "xref.text.caption_text",
            (_, ReferenceText::ParagraphNumber) => "xref.text.paragraph_number",
            (_, ReferenceText::ParagraphNumberAlone) => "xref.text.paragraph_number_alone",
            (_, ReferenceText::FullParagraphNumber) => "xref.text.paragraph_number_full",
            (_, ReferenceText::Position) => "xref.text.position",
            (_, _) => "xref.text.number",
        }
    }
}

/// The 相互参照 dialog's choices; the target is picked by its index in
/// [`WordCrossReferences::reference_targets`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossReferenceDialog {
    pub kind: ReferenceType,
    pub text: ReferenceText,
    /// ハイパーリンクとして挿入する.
    pub hyperlink: bool,
    pub selected: Option<usize>,
    /// The types the list offers: the fixed ones, then a caption label each.
    pub kinds: Vec<ReferenceType>,
}

impl CrossReferenceDialog {
    /// Picks another type: its first text, nothing selected.
    pub fn set_kind(&mut self, kind: ReferenceType) {
        self.text = kind.texts()[0];
        self.kind = kind;
        self.selected = None;
    }
}

/// The caption labels a document numbers (its `SEQ` identifiers), after
/// Word's own three.
pub fn caption_labels_in(targets: &[CrossReferenceTarget], extra: &[String]) -> Vec<String> {
    let mut labels: Vec<String> = ["図", "表", "数式"]
        .iter()
        .map(|label| label.to_string())
        .collect();
    for label in extra {
        if !labels.contains(label) {
            labels.push(label.clone());
        }
    }
    for target in targets {
        if let Some(label) = &target.caption_label {
            if !labels.contains(label) {
                labels.push(label.clone());
            }
        }
    }
    labels
}

/// Cross-references over every session.
pub trait WordCrossReferences: WordSession {
    /// The dialog, opened on 見出し.
    fn cross_reference_dialog(&self, custom_labels: &[String]) -> CrossReferenceDialog {
        let targets = self.word_document().cross_reference_targets();
        let mut kinds = vec![
            ReferenceType::NumberedItem,
            ReferenceType::Heading,
            ReferenceType::Bookmark,
            ReferenceType::Footnote,
            ReferenceType::Endnote,
        ];
        kinds.extend(
            caption_labels_in(&targets, custom_labels)
                .into_iter()
                .map(ReferenceType::Caption),
        );
        CrossReferenceDialog {
            kind: ReferenceType::Heading,
            text: ReferenceText::Text,
            hyperlink: true,
            selected: None,
            kinds,
        }
    }

    /// 参照先: the targets of a type, in document order.
    fn reference_targets(&self, kind: &ReferenceType) -> Vec<CrossReferenceTarget> {
        self.word_document()
            .cross_reference_targets()
            .into_iter()
            .filter(|target| match kind {
                ReferenceType::NumberedItem => {
                    target.target_type == CrossReferenceTargetType::NumberedItem
                }
                ReferenceType::Heading => target.target_type == CrossReferenceTargetType::Heading,
                ReferenceType::Bookmark => target.target_type == CrossReferenceTargetType::Bookmark,
                ReferenceType::Footnote => target.target_type == CrossReferenceTargetType::Footnote,
                ReferenceType::Endnote => target.target_type == CrossReferenceTargetType::Endnote,
                ReferenceType::Caption(label) => target.caption_label.as_ref() == Some(label),
            })
            .collect()
    }

    /// 挿入: the field at the caret (after the selection), one undo step.
    /// Returns where the caret goes: after the field.
    fn insert_cross_reference(
        &mut self,
        target: &CrossReferenceTarget,
        text: ReferenceText,
        hyperlink: bool,
    ) -> Result<Position, String> {
        let at = match self.selection_range() {
            Some(range) => range.normalized().1,
            None => TextPosition::new(0, 0),
        };
        let kind = match text {
            ReferenceText::Text => CrossReferenceKind::Text,
            ReferenceText::Page => CrossReferenceKind::Page,
            ReferenceText::Number if target.target_type == CrossReferenceTargetType::Caption => {
                CrossReferenceKind::LabelAndNumber
            }
            ReferenceText::Number => CrossReferenceKind::Number,
            ReferenceText::CaptionText => CrossReferenceKind::CaptionText,
            ReferenceText::ParagraphNumber => CrossReferenceKind::ParagraphNumber,
            ReferenceText::ParagraphNumberAlone => CrossReferenceKind::ParagraphNumberAlone,
            ReferenceText::FullParagraphNumber => CrossReferenceKind::FullParagraphNumber,
            ReferenceText::Position => CrossReferenceKind::Position,
        };
        // A page reference is written with its page, not to be found out by
        // the next update.
        let page_labels = (kind == CrossReferenceKind::Page && self.has_page_labels()).then(|| {
            self.complete_layout();
            self.paragraph_page_labels()
        });
        let target = target.clone();
        edit_document(
            self,
            "insert_cross_reference",
            false,
            move |document, selection| {
                let form = CrossReferenceForm {
                    hyperlink,
                    include_position: false,
                    page_labels: page_labels.as_ref(),
                };
                let caret = document.insert_target_cross_reference_at_caret(
                    SelectionRange::collapsed(at),
                    &target,
                    kind,
                    form,
                )?;
                *selection = Some(caret);
                Ok(())
            },
        )?;
        Ok(self
            .selection_range()
            .map(|range| (range.focus.paragraph, range.focus.offset))
            .unwrap_or((at.paragraph, at.offset)))
    }
}

impl<T: WordSession + ?Sized> WordCrossReferences for T {}
