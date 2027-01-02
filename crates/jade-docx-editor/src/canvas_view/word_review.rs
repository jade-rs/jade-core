//! The browser entry points for Word's フィールド tools and 編集の制限: update,
//! lock, unlink, insert and edit field codes, the document's プロパティ, and
//! the restriction kinds, their exceptions (ranges everyone may edit) and
//! the 書き込みパスワード / 読み取り専用を推奨 pair.
//!
//! Each edit is one undo step and re-lays the whole document out: a field's
//! result or a restriction can change anything after it.

use super::word_parity::{camel_keys, snake_case};
use super::*;
use crate::commands::insert_image::InsertImageCommand;
use crate::commands::insert_signature_line::InsertSignatureLineCommand;
use crate::commands::snapshot_edit::{EditScope, SnapshotEditCommand};
use crate::fields::{
    self, DocumentProperties, FieldCommand, FieldEnvironment, FieldScope, FieldUpdate,
};
use crate::word::references::toc;
use crate::word_document::{
    AltText, EditingKind, EditingRestriction, PasswordHash, WriteProtection,
};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldInfoJs {
    code: String,
    name: String,
    result: String,
    locked: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldPromptJs {
    key: String,
    field: String,
    prompt: String,
    default: String,
}

/// What the restriction pane shows; the password hash never leaves the
/// worker.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EditingRestrictionJs {
    kind: Option<&'static str>,
    formatting: bool,
    enforced: bool,
    has_password: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EditablePositionJs {
    paragraph: usize,
    offset: usize,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EditableRangeJs {
    id: String,
    start: EditablePositionJs,
    end: EditablePositionJs,
    editors: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AltTextJs {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    decorative: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SignatureLineJs {
    paragraph: usize,
    run: usize,
    #[serde(flatten)]
    line: jade_docx_reader::SignatureLine,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct WriteProtectionJs {
    recommended: bool,
    has_password: bool,
}

fn json_js<T: serde::Serialize>(value: &T) -> JsValue {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .unwrap_or(JsValue::NULL)
}

fn field_scope(scope: &str, selection: SelectionRange) -> Result<FieldScope, JsValue> {
    match scope {
        "selection" => Ok(FieldScope::Selection(selection)),
        "document" => Ok(FieldScope::Document),
        _ => Err(JsValue::from_str(
            "field scope must be selection or document",
        )),
    }
}

/// A 16-byte salt the worker drew from `crypto.getRandomValues`.
fn salt_of(salt: &[u8]) -> Result<[u8; 16], JsValue> {
    salt.try_into()
        .map_err(|_| JsValue::from_str("a password salt must be 16 random bytes"))
}

fn editing_kind(kind: Option<String>) -> Result<Option<EditingKind>, JsValue> {
    kind.filter(|kind| !kind.is_empty())
        .map(|kind| {
            EditingKind::from_attribute(&kind).ok_or_else(|| {
                JsValue::from_str(
                    "restriction kind must be readOnly, comments, trackedChanges or forms",
                )
            })
        })
        .transpose()
}

impl OffscreenDocumentView {
    // Field discovery needs the raw XML and its model bindings, which
    // initial-render loading defers until the first operation that needs them.
    pub(super) fn prepare_field_xml(&self) -> Result<(), JsValue> {
        let prepared = {
            let mut state = self.state.borrow_mut();
            if let Some(document) = state.word_doc.as_mut() {
                let changed = document
                    .ensure_roundtrip_xml()
                    .map_err(|error| JsValue::from_str(&error.to_string()))?;
                changed.then(|| document.document.clone()).flatten()
            } else {
                None
            }
        };
        if let Some(document) = prepared {
            // XML binding replaces the model Rc. Code display must render
            // the bound runs rather than the initial unbound model.
            let mut renderer = self.renderer.borrow_mut();
            renderer.drop_document_cache();
            renderer.restore_document_cache(document);
        }
        Ok(())
    }

    /// What field evaluation needs from the browser: the clock, the author
    /// name the editor records revisions under, and the laid-out pages.
    fn field_environment(&self, answers: HashMap<String, String>) -> FieldEnvironment {
        let now = js_sys::Date::new_0();
        let state = self.state.borrow();
        let renderer = self.renderer.borrow();
        let paragraph_count = state
            .word_doc
            .as_ref()
            .map_or(0, WordDocument::paragraph_count);
        let paragraph_pages = (0..paragraph_count)
            .filter_map(|index| {
                renderer
                    .cached_paragraph_start_page(index)
                    .map(|page| (index, page))
            })
            .collect();
        FieldEnvironment {
            now: {
                let clock = current_field_datetime();
                jade_docx_reader::field_datetime::FieldDateTime {
                    year: clock.year,
                    month: clock.month,
                    day: clock.day,
                    hour: clock.hour,
                    minute: clock.minute,
                    second: clock.second,
                    weekday: clock.weekday,
                }
            },
            // getTimezoneOffset is minutes *west* of UTC.
            utc_offset_seconds: -(now.get_timezone_offset() as i64) * 60,
            user_name: state.options.author_name_or_default(),
            page_count: Some(renderer.page_count()).filter(|count| *count > 0),
            paragraph_pages,
            page_labels: renderer.displayed_page_labels(),
            page_labels_from_layout: renderer.has_page_labels(),
            prompt_answers: answers,
            ..FieldEnvironment::default()
        }
    }

    /// Whether [`Self::apply_document_command`] runs its command: not in
    /// preview, nor while a header or footer is being edited.
    pub(super) fn document_commands_allowed(&self) -> bool {
        !self.state.borrow().preview_mode && self.body_commands_allowed()
    }

    /// Runs one field or protection command over the whole document.
    pub(super) fn apply_document_command(
        &self,
        command: impl FnOnce(SelectionRange) -> Box<dyn Command>,
    ) -> Result<JsValue, JsValue> {
        self.apply_document_command_at(None, command)
    }

    /// [`Self::apply_document_command`] whose repaint keeps paragraph
    /// `anchor`'s page in view (`apply_inline_style_anchored`).
    pub(super) fn apply_document_command_at(
        &self,
        anchor: Option<usize>,
        command: impl FnOnce(SelectionRange) -> Box<dyn Command>,
    ) -> Result<JsValue, JsValue> {
        let command = RefCell::new(Some(command));
        self.apply_inline_style_anchored(
            |_| {},
            |selection| {
                let make = command
                    .borrow_mut()
                    .take()
                    .expect("the command factory runs once");
                make(selection)
            },
            InlineEditScope::FullDocument,
            anchor,
        )
    }

    fn restriction_command(
        name: &'static str,
        restriction: EditingRestriction,
    ) -> Box<dyn Command> {
        Box::new(SnapshotEditCommand::with_scope(
            name,
            EditScope::Paragraphs(None),
            move |document| document.set_editing_restriction(Some(&restriction)),
        ))
    }
}

#[wasm_bindgen]
impl OffscreenDocumentView {
    /// The fields the selection touches (the one at a caret), as フィールドの
    ///編集 shows them.
    #[wasm_bindgen(js_name = fieldsAtSelection)]
    pub fn fields_at_selection(&self) -> Result<JsValue, JsValue> {
        self.prepare_field_xml()?;
        let selection = self.current_selection();
        let state = self.state.borrow();
        let Some(document) = state.word_doc.as_ref() else {
            return Ok(JsValue::NULL);
        };
        let fields: Vec<FieldInfoJs> = fields::fields_at(document, selection)
            .into_iter()
            .map(|field| FieldInfoJs {
                code: field.code,
                name: field.name,
                result: field.result,
                locked: field.locked,
            })
            .collect();
        Ok(json_js(&fields))
    }

    /// The ASK / FILLIN prompts an update of `scope` (`selection` or
    /// `document`) would show. Pass their answers to `updateFields` by key.
    #[wasm_bindgen(js_name = fieldPrompts)]
    pub fn field_prompts(&self, scope: String) -> Result<JsValue, JsValue> {
        let scope = field_scope(&scope, self.current_selection())?;
        self.prepare_field_xml()?;
        let state = self.state.borrow();
        let Some(document) = state.word_doc.as_ref() else {
            return Ok(JsValue::NULL);
        };
        let prompts: Vec<FieldPromptJs> = fields::field_prompts(document, scope)
            .into_iter()
            .map(|prompt| FieldPromptJs {
                key: prompt.key,
                field: prompt.field,
                prompt: prompt.prompt,
                default: prompt.default,
            })
            .collect();
        Ok(json_js(&prompts))
    }

    /// F9: updates the fields of `scope` (`selection` or `document`), with
    /// `answers` (`{ key: text }`) for its ASK and FILLIN prompts. The tables
    /// of contents among them are made again, or, with `page_numbers_only`,
    /// keep their entries. The page numbers written are those of the document
    /// as the update leaves it. One undo step, and none when nothing changes.
    #[wasm_bindgen(js_name = updateFields)]
    pub fn update_fields(
        &self,
        scope: String,
        answers: JsValue,
        page_numbers_only: Option<bool>,
    ) -> Result<JsValue, JsValue> {
        let within = |view: &Self| field_scope(&scope, view.current_selection());
        let answers: HashMap<String, String> = if answers.is_null() || answers.is_undefined() {
            HashMap::new()
        } else {
            serde_wasm_bindgen::from_value(answers)
                .map_err(|error| JsValue::from_str(&format!("invalid field answers: {error}")))?
        };
        // Every page's number first: a lazily laid out document has only
        // the pages the viewport needed. A page left unlaid keeps its
        // fields' results.
        if self.document_commands_allowed() {
            self.complete_layout()?;
        }
        let revision = || self.state.borrow().command_executor.history_revision();
        let since = revision();
        let mut env = self.field_environment(answers.clone());
        if page_numbers_only == Some(true) {
            env.update = FieldUpdate::TablePageNumbers;
        }
        let range = within(self)?;
        let tables = |range| {
            (self.state.borrow().word_doc.as_ref())
                .map(|document| fields::tables_of_contents_in_scope(document, range))
                .unwrap_or_default()
        };
        let tables = tables(range);
        let mut payload =
            self.apply_document_command(move |_| Box::new(FieldCommand::update(range, env)))?;
        for _ in 0..toc::MAX_TOC_PASSES {
            payload = self.settle_tables_of_contents(payload, None, tables.clone(), since)?;
            if revision() == since {
                break;
            }
            // The rest of the update can have moved what a PAGEREF names.
            let range = within(self)?;
            let mut env = self.field_environment(answers.clone());
            env.update = FieldUpdate::PageNumbers;
            let before = revision();
            let repainted =
                self.apply_document_command(move |_| Box::new(FieldCommand::update(range, env)))?;
            if revision() == before {
                break;
            }
            payload = self.join_repaint(payload, repainted, before)?;
        }
        Ok(payload)
    }

    /// ⌘F11 / ⌘⇧F11: locks or unlocks the fields of `scope`.
    #[wasm_bindgen(js_name = setFieldsLocked)]
    pub fn set_fields_locked(&self, scope: String, locked: bool) -> Result<JsValue, JsValue> {
        let scope = field_scope(&scope, self.current_selection())?;
        self.apply_document_command(move |_| Box::new(FieldCommand::lock(scope, locked)))
    }

    /// ⌘⇧F9: replaces the fields of `scope` by their results.
    #[wasm_bindgen(js_name = unlinkFields)]
    pub fn unlink_fields(&self, scope: String) -> Result<JsValue, JsValue> {
        let scope = field_scope(&scope, self.current_selection())?;
        self.apply_document_command(move |_| Box::new(FieldCommand::unlink(scope)))
    }

    /// 挿入 › フィールド: a field with `code` (`PAGE \* roman`, `AUTHOR`, …) in
    /// place of the selection, evaluated now.
    #[wasm_bindgen(js_name = insertFieldCode)]
    pub fn insert_field_code(&self, code: String) -> Result<JsValue, JsValue> {
        if code.trim().is_empty() {
            return Err(JsValue::from_str("a field code must not be empty"));
        }
        // Every page's number first, as `updateFields`, for a code that
        // reads one: a PAGE or PAGEREF on a page the lazy layout has not
        // reached would get an empty result, which the saved file keeps.
        // Not when the command would not run (preview, a header open).
        if self.document_commands_allowed() && fields::code_reads_pages(&code) {
            self.complete_layout()?;
        }
        let env = self.field_environment(HashMap::new());
        self.apply_document_command(move |_| Box::new(FieldCommand::insert(code, env)))
    }

    /// フィールドの編集: gives the field at the selection `code`, evaluated now.
    #[wasm_bindgen(js_name = editFieldCode)]
    pub fn edit_field_code(&self, code: String) -> Result<JsValue, JsValue> {
        if code.trim().is_empty() {
            return Err(JsValue::from_str("a field code must not be empty"));
        }
        // Every page's number first, as `updateFields`, for a code that
        // reads one: a PAGE or PAGEREF on a page the lazy layout has not
        // reached would get an empty result, which the saved file keeps.
        // Not when the command would not run (preview, a header open).
        if self.document_commands_allowed() && fields::code_reads_pages(&code) {
            self.complete_layout()?;
        }
        let env = self.field_environment(HashMap::new());
        self.apply_document_command(move |selection| {
            Box::new(FieldCommand::edit(selection, code, env))
        })
    }

    /// The document's プロパティ (core, app and custom), in camelCase.
    #[wasm_bindgen(js_name = documentProperties)]
    pub fn document_properties(&self) -> JsValue {
        let state = self.state.borrow();
        let Some(document) = state.word_doc.as_ref() else {
            return JsValue::NULL;
        };
        serde_json::to_value(fields::document_properties(document))
            .map(camel_keys)
            .map(|json| json_js(&json))
            .unwrap_or(JsValue::NULL)
    }

    /// Sets the properties `patch` names; the rest stay as they are.
    #[wasm_bindgen(js_name = setDocumentProperties)]
    pub fn set_document_properties(&self, patch: JsValue) -> Result<JsValue, JsValue> {
        let patch: serde_json::Value = serde_wasm_bindgen::from_value(patch)
            .map_err(|error| JsValue::from_str(&format!("invalid document properties: {error}")))?;
        let current = {
            let state = self.state.borrow();
            let document = state
                .word_doc
                .as_ref()
                .ok_or_else(|| JsValue::from_str("No document loaded"))?;
            serde_json::to_value(fields::document_properties(document))
                .map_err(|error| JsValue::from_str(&error.to_string()))?
        };
        // Only the property names are camelCase; a custom property's value
        // keeps its own tags.
        let (Some(patch), serde_json::Value::Object(mut merged)) = (
            patch.as_object().map(|patch| {
                patch
                    .iter()
                    .map(|(key, value)| (snake_case(key), value.clone()))
                    .collect::<serde_json::Map<_, _>>()
            }),
            current,
        ) else {
            return Err(JsValue::from_str("document properties must be an object"));
        };
        for (key, value) in patch {
            if !merged.contains_key(&key) {
                return Err(JsValue::from_str(&format!(
                    "invalid document properties: unknown field `{key}`"
                )));
            }
            merged.insert(key, value);
        }
        let properties: DocumentProperties =
            serde_json::from_value(serde_json::Value::Object(merged)).map_err(|error| {
                JsValue::from_str(&format!("invalid document properties: {error}"))
            })?;
        self.apply_document_command(move |_| Box::new(FieldCommand::properties(properties)))
    }

    /// The document's 編集の制限, enforced or not; `null` when it has none.
    #[wasm_bindgen(js_name = editingRestriction)]
    pub fn editing_restriction(&self) -> JsValue {
        let state = self.state.borrow();
        state
            .word_doc
            .as_ref()
            .and_then(WordDocument::editing_restriction)
            .map_or(JsValue::NULL, |restriction| {
                json_js(&EditingRestrictionJs {
                    kind: restriction.kind.map(EditingKind::attribute),
                    formatting: restriction.formatting,
                    enforced: restriction.enforced,
                    has_password: restriction.password.is_some(),
                })
            })
    }

    /// 保護の開始: restricts editing to `kind` (`readOnly`, `comments`,
    /// `trackedChanges`, `forms`, or `null` with `formatting` alone), with
    /// `password` hashed over `salt` when one is given.
    #[wasm_bindgen(js_name = startEditingRestriction)]
    pub fn start_editing_restriction(
        &self,
        kind: Option<String>,
        formatting: bool,
        password: Option<String>,
        salt: &[u8],
    ) -> Result<JsValue, JsValue> {
        let kind = editing_kind(kind)?;
        if kind.is_none() && !formatting {
            return Err(JsValue::from_str("choose what the restriction allows"));
        }
        let salt = salt_of(salt)?;
        let restriction = EditingRestriction {
            kind,
            formatting,
            enforced: true,
            password: password
                .filter(|password| !password.is_empty())
                .map(|password| PasswordHash::new(&password, &salt)),
        };
        self.apply_document_command(move |_| {
            Self::restriction_command("set_editing_restriction", restriction)
        })
    }

    /// 保護の中止: verify the password; retain the choices for next time.
    #[wasm_bindgen(js_name = stopEditingRestriction)]
    pub fn stop_editing_restriction(&self, password: String) -> Result<JsValue, JsValue> {
        let Some(restriction) = self
            .state
            .borrow()
            .word_doc
            .as_ref()
            .and_then(WordDocument::editing_restriction)
        else {
            return Ok(JsValue::NULL);
        };
        if let Some(hash) = &restriction.password {
            hash.verify_for_unlock(&password)
                .map_err(|error| JsValue::from_str(&error))?;
        }
        let stopped = EditingRestriction {
            enforced: false,
            password: None,
            ..restriction
        };
        self.apply_document_command(move |_| {
            Self::restriction_command("set_editing_restriction", stopped)
        })
    }

    /// The exceptions of a restriction: the body ranges everyone (or an
    /// editor) may change.
    #[wasm_bindgen(js_name = editableRanges)]
    pub fn editable_ranges(&self) -> JsValue {
        let state = self.state.borrow();
        let ranges: Vec<EditableRangeJs> = state
            .word_doc
            .as_ref()
            .map(WordDocument::editable_ranges)
            .unwrap_or_default()
            .into_iter()
            .map(|range| EditableRangeJs {
                id: range.id,
                start: EditablePositionJs {
                    paragraph: range.start.0,
                    offset: range.start.1,
                },
                end: EditablePositionJs {
                    paragraph: range.end.0,
                    offset: range.end.1,
                },
                editors: range.editors,
            })
            .collect();
        json_js(&ranges)
    }

    /// 例外処理 › すべてのユーザー for the selected paragraphs.
    #[wasm_bindgen(js_name = addEditableRange)]
    pub fn add_editable_range(&self) -> Result<JsValue, JsValue> {
        let (start, end) = self.current_selection().normalized();
        let (first, last) = (start.paragraph, end.paragraph);
        self.apply_document_command(move |_| {
            Box::new(SnapshotEditCommand::with_scope(
                "add_editable_range_restriction",
                EditScope::Paragraphs(Some((first, last))),
                move |document| {
                    document
                        .add_editable_paragraphs(first, last, "everyone")
                        .map(|_| ())
                },
            ))
        })
    }

    /// Takes an exception out by its id.
    #[wasm_bindgen(js_name = removeEditableRange)]
    pub fn remove_editable_range(&self, id: String) -> Result<JsValue, JsValue> {
        self.apply_document_command(move |_| {
            Box::new(SnapshotEditCommand::new(
                "remove_editable_range_restriction",
                move |document| document.remove_editable_range(&id),
            ))
        })
    }

    /// 書き込みパスワード and 読み取り専用を推奨; `null` when neither is set.
    #[wasm_bindgen(js_name = writeProtection)]
    pub fn write_protection(&self) -> JsValue {
        let state = self.state.borrow();
        state
            .word_doc
            .as_ref()
            .and_then(WordDocument::write_protection)
            .map_or(JsValue::NULL, |protection| {
                json_js(&WriteProtectionJs {
                    recommended: protection.recommended,
                    has_password: protection.password.is_some(),
                })
            })
    }

    /// Sets 読み取り専用を推奨 and the 書き込みパスワード together: `password`
    /// `undefined` keeps the current one, `""` removes it.
    #[wasm_bindgen(js_name = setWriteProtection)]
    pub fn set_write_protection(
        &self,
        recommended: bool,
        password: Option<String>,
        salt: &[u8],
    ) -> Result<JsValue, JsValue> {
        let salt = salt_of(salt)?;
        let current = self
            .state
            .borrow()
            .word_doc
            .as_ref()
            .and_then(WordDocument::write_protection);
        let password = match password.as_deref() {
            Some("") => None,
            Some(password) => Some(PasswordHash::new(password, &salt)),
            None => current.and_then(|protection| protection.password),
        };
        let protection = WriteProtection {
            recommended,
            password,
        };
        self.apply_document_command(move |_| {
            Box::new(SnapshotEditCommand::with_scope(
                "set_write_protection",
                EditScope::Paragraphs(None),
                move |document| document.set_write_protection(Some(&protection)),
            ))
        })
    }

    /// The selected picture's or shape's 代替テキスト; `null` with no object
    /// selected.
    #[wasm_bindgen(js_name = objectAltText)]
    pub fn object_alt_text(&self) -> JsValue {
        let state = self.state.borrow();
        let (Some(target), Some(document)) = (state.object_selection, state.word_doc.as_ref())
        else {
            return JsValue::NULL;
        };
        document
            .object_alt_text(target)
            .map_or(JsValue::NULL, |alt| {
                json_js(&AltTextJs {
                    description: alt.description,
                    decorative: alt.decorative,
                })
            })
    }

    /// Sets the selected object's 代替テキスト (`{ description, decorative }`);
    /// a decorative object keeps no description, as in Word.
    #[wasm_bindgen(js_name = setObjectAltText)]
    pub fn set_object_alt_text(&self, alt: JsValue) -> Result<JsValue, JsValue> {
        let alt: AltTextJs = serde_wasm_bindgen::from_value(alt)
            .map_err(|error| JsValue::from_str(&format!("invalid alt text: {error}")))?;
        let Some(target) = self.state.borrow().object_selection else {
            return Ok(JsValue::NULL);
        };
        let paragraph = target.paragraph_index;
        let alt = AltText {
            description: alt.description,
            decorative: alt.decorative,
        };
        self.apply_document_command(move |_| {
            Box::new(SnapshotEditCommand::with_scope(
                "set_object_alt_text",
                EditScope::Paragraphs(Some((paragraph, paragraph))),
                move |document| document.set_object_alt_text(target, &alt),
            ))
        })
    }

    /// 挿入 ▸ 署名欄: `image` (the line's picture, drawn by the caller) at
    /// the caret, made a signature line asking `line`'s signer to sign.
    #[wasm_bindgen(js_name = insertSignatureLine)]
    pub fn insert_signature_line(
        &self,
        image: Vec<u8>,
        mime_type: String,
        width_px: f64,
        height_px: f64,
        line: JsValue,
    ) -> Result<JsValue, JsValue> {
        let line: jade_docx_reader::SignatureLine = serde_wasm_bindgen::from_value(line)
            .map_err(|error| JsValue::from_str(&format!("invalid signature line: {error}")))?;
        // The page images are cached by page; the new picture joins them.
        self.state.borrow_mut().paged_images.clear();
        self.apply_document_command(move |selection| {
            Box::new(InsertSignatureLineCommand::new(
                InsertImageCommand::new(
                    selection, image, mime_type, width_px, height_px, None, None,
                ),
                line,
            ))
        })
    }

    /// The document's signature lines, with where their pictures are.
    #[wasm_bindgen(js_name = signatureLines)]
    pub fn signature_lines(&self) -> JsValue {
        let state = self.state.borrow();
        let lines: Vec<SignatureLineJs> = state
            .word_doc
            .as_ref()
            .map(WordDocument::signature_lines)
            .unwrap_or_default()
            .into_iter()
            .map(|(paragraph, run, line)| SignatureLineJs {
                paragraph,
                run,
                line,
            })
            .collect();
        json_js(&lines)
    }
}
