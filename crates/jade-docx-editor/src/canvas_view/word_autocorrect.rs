//! Word's オートコレクト while typing, from [`crate::word::autocorrect`]: after
//! a word ends, the paragraph's corrections — the replacement list,
//! capitals, quotes, ordinals, fractions, dashes, 長音, the spaces between
//! Japanese and Latin text — as an undo step of their own, as Word makes
//! them. Off until a host turns it on; when on, a keystroke that ends no
//! word costs one check of its last character.

use super::word_models::{from_js, to_js};
use super::*;
use crate::word::autocorrect::{
    corrections, flag_mut, heading_from, is_trigger, list_start, on_enter, AutoCorrectOptions,
    WordAutoCorrect, AUTOCORRECT_KEYS, AUTOFORMAT_KEYS,
};
use serde_json::{json, Map, Value};

/// How far after the paragraph Enter ended a 結語 or 以上 is looked for.
const FOLLOWING_PARAGRAPHS: usize = 200;

/// The settings as script passes them: flags by key and, when given, the
/// whole replacement list.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AutoCorrectOptionsJs {
    #[serde(default)]
    flags: std::collections::HashMap<String, bool>,
    #[serde(default)]
    entries: Option<Vec<(String, String)>>,
}

fn options_js(options: &AutoCorrectOptions) -> Value {
    let mut flags = Map::new();
    let mut copy = options.clone();
    for key in AUTOCORRECT_KEYS.iter().chain(AUTOFORMAT_KEYS.iter()) {
        if let Some(flag) = flag_mut(&mut copy, key) {
            flags.insert((*key).to_string(), Value::Bool(*flag));
        }
    }
    json!({
        "flags": flags,
        "entries": options.entries,
        "autocorrectKeys": AUTOCORRECT_KEYS,
        "autoformatKeys": AUTOFORMAT_KEYS,
    })
}

impl OffscreenDocumentView {
    /// The text the view shows of paragraph `index` (a surface index): what
    /// AutoCorrect reads, as text the view hides is not beside the caret.
    fn shown_surface_text(&self, index: usize) -> Option<crate::word::ShownText> {
        let state = self.state.borrow();
        let document = state.word_doc.as_ref()?;
        document.paragraph(index)?;
        let hidden = (self.renderer.borrow()).hidden_text(document, index, &state.options);
        Some(document.shown_paragraph_text(index, &hidden))
    }
}

#[wasm_bindgen]
impl OffscreenDocumentView {
    /// オートコレクトのオプション: the settings and whether it is on.
    #[wasm_bindgen(js_name = autoCorrectOptions)]
    pub fn auto_correct_options(&self) -> JsValue {
        let state = self.state.borrow();
        let enabled = state.word_autocorrect.is_some();
        let options = state.word_autocorrect.clone().unwrap_or_default();
        let mut value = options_js(&options);
        value["enabled"] = Value::Bool(enabled);
        to_js(&value)
    }

    /// Turns オートコレクト on with `options` (`{flags, entries}`, the rest
    /// Word's defaults), or off with `null`.
    #[wasm_bindgen(js_name = setAutoCorrectOptions)]
    pub fn set_auto_correct_options(&self, options: JsValue) -> Result<(), JsValue> {
        let next = if options.is_null() || options.is_undefined() {
            None
        } else {
            let js: AutoCorrectOptionsJs = from_js(options, "autocorrect options")?;
            let mut options = AutoCorrectOptions::default();
            for (key, value) in js.flags {
                *flag_mut(&mut options, &key).ok_or_else(|| {
                    JsValue::from_str(&format!("unknown autocorrect option {key}"))
                })? = value;
            }
            if let Some(entries) = js.entries {
                options.entries = entries;
            }
            Some(options)
        };
        self.state.borrow_mut().word_autocorrect = next;
        Ok(())
    }

    /// After Enter: when 入力オートフォーマット is on, what Enter makes of the
    /// paragraph it ended — a border from a line of dashes, the 結語 for a
    /// 頭語, 以上 under 記 — or, two Enters after a short line, that line as
    /// 見出し 1. One undo step; `null` when there is nothing to do.
    #[wasm_bindgen(js_name = autoCorrectAfterEnter)]
    pub fn auto_correct_after_enter(&self) -> Result<JsValue, JsValue> {
        enum Action {
            Format(usize, crate::word::autocorrect::EnterFormat),
            Heading(usize),
        }
        let action = {
            let state = self.state.borrow();
            let (Some(options), Some(document), Some(selection)) = (
                state.word_autocorrect.as_ref(),
                state.word_doc.as_ref(),
                state.selection.filter(|range| range.is_collapsed()),
            ) else {
                return Ok(JsValue::NULL);
            };
            let paragraph = selection.focus.paragraph;
            let Some(ended) = paragraph.checked_sub(1) else {
                return Ok(JsValue::NULL);
            };
            let shown = |index| {
                self.shown_surface_text(index)
                    .map(|text| text.as_str().to_string())
            };
            let text = shown(ended).unwrap_or_default();
            if text.trim().is_empty() {
                // Two Enters: the line before the empty one may be a heading.
                match ended.checked_sub(1) {
                    Some(previous)
                        if heading_from(&shown(previous).unwrap_or_default(), options) =>
                    {
                        Action::Heading(previous)
                    }
                    _ => return Ok(JsValue::NULL),
                }
            } else {
                let following: String = (paragraph..document.paragraph_count())
                    .take(FOLLOWING_PARAGRAPHS)
                    .filter_map(shown)
                    .collect::<Vec<_>>()
                    .join("\n");
                match on_enter(&text, &following, options) {
                    Some(format) => Action::Format(ended, format),
                    None => return Ok(JsValue::NULL),
                }
            }
        };
        self.run_word_session("word_autocorrect_enter", move |session| match action {
            Action::Format(paragraph, format) => session.format_on_enter(paragraph, &format),
            Action::Heading(paragraph) => session.make_heading(paragraph),
        })
    }

    /// After typing: when オートコレクト is on and the character before the
    /// caret ends a word, the paragraph's corrections are made as one undo
    /// step and the caret follows them. `null` when there is nothing to do.
    #[wasm_bindgen(js_name = autoCorrectAtCaret)]
    pub fn auto_correct_at_caret(&self) -> Result<JsValue, JsValue> {
        let (paragraph, from_end, fixes) = {
            let state = self.state.borrow();
            let Some(options) = state.word_autocorrect.as_ref() else {
                return Ok(JsValue::NULL);
            };
            let Some(position) = state
                .selection
                .filter(|range| range.is_collapsed())
                .map(|range| range.focus)
            else {
                return Ok(JsValue::NULL);
            };
            let (Some(document), Some(shown)) = (
                state.word_doc.as_ref(),
                self.shown_surface_text(position.paragraph),
            ) else {
                return Ok(JsValue::NULL);
            };
            let text = shown.as_str();
            let caret = shown.shown_before(position.offset);
            if !text.is_char_boundary(caret)
                || !text[..caret].chars().next_back().is_some_and(is_trigger)
            {
                return Ok(JsValue::NULL);
            }
            // "1. ", "* ", "・" and a space: the paragraph becomes a list.
            if let Some(mut list) = list_start(text, caret, options) {
                let paragraph = position.paragraph;
                list.marker = shown.document_range(0..list.marker).end;
                drop(state);
                return self.run_word_session("word_autocorrect_list", move |session| {
                    session.start_list(paragraph, &list)
                });
            }
            let mut fixes = corrections(text, caret, options);
            if fixes.is_empty() {
                return Ok(JsValue::NULL);
            }
            for fix in &mut fixes {
                let range = shown.document_range(fix.start..fix.end);
                (fix.start, fix.end) = (range.start, range.end);
            }
            // The fixes are before the caret, so what follows it stays.
            let from_end = document
                .rendered_paragraph_len(position.paragraph)
                .saturating_sub(position.offset);
            (position.paragraph, from_end, fixes)
        };
        let mut commands = Vec::new();
        let mut sorted = fixes.clone();
        sorted.sort_by(|a, b| b.start.cmp(&a.start));
        for fix in &sorted {
            commands.push(HeadlessCommand::ReplaceRange {
                start_paragraph: paragraph,
                start_offset: fix.start,
                end_paragraph: paragraph,
                end_offset: fix.end,
                text: fix.text.clone(),
            });
            if let Some((from, to)) = fix.superscript {
                commands.push(HeadlessCommand::ApplySuperscript {
                    start_paragraph: paragraph,
                    start_offset: fix.start + from,
                    end_paragraph: paragraph,
                    end_offset: fix.start + to,
                    enabled: true,
                });
            }
        }
        self.apply_paragraph_style_headless_many_with(
            move |_, _| commands,
            HeadlessApplyOverrides {
                dirty_from: Some(paragraph),
                dirty_to: None,
                formats_new_text: false,
                selection_after: Some(Box::new(move |document| {
                    let end = document.rendered_paragraph_len(paragraph);
                    Some(SelectionRange::collapsed(TextPosition::new(
                        paragraph,
                        end.saturating_sub(from_end),
                    )))
                })),
            },
        )
    }
}
