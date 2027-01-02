//! A selection that holds a part of what a field shows and something beside
//! it. What is typed over it is outside the field, where the next update
//! leaves it, and what is not selected stays, the field's code included.

use jade_docx_editor::fields::{FieldCommand, FieldEnvironment, FieldScope};
use jade_docx_editor::headless_api::{
    apply_headless_commands_with_executor_to_document, copy_with_text_over,
};
use jade_selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

mod common;

/// The paragraphs of a story as text: `{` and `}` around what a reference
/// shows, `<` and `>` around what a field that is a link does, `[` and `]`
/// around a bookmark, `¶` after each paragraph.
const ACROSS: &str = "甲{丙丁戊}己{辛壬癸}子¶丑{寅卯辰}巳¶";
const SIDE_BY_SIDE: &str = "甲{丙丁戊}{辛壬癸}子¶{寅卯辰}¶";
const OVER_PARAGRAPHS: &str = "甲{乙丙¶丁戊¶己庚}辛¶子¶";
const FROM_A_PARAGRAPH_ON: &str = "甲¶{乙丙¶丁戊}¶己¶";
const IN_A_LINK: &str = "甲{庚}<壬癸{子丑}寅>辰¶";
const IN_A_REFERENCE: &str = "甲<庚>{壬{子丑}{寅卯}}{辰}巳¶";
const NESTED_OVER_PARAGRAPHS: &str = "甲{庚}{壬¶癸{子丑}寅}辰¶";
const AROUND_A_FIELD: &str = "甲[乙{丙丁}戊]己¶庚¶";
const IN_A_RESULT: &str = "甲{乙}{丙[丁戊]己}庚¶";
const INTO_A_RESULT: &str = "甲[乙{丙]丁}戊¶{己}庚¶";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Body,
    Cell,
    Note,
}

fn text(ch: char) -> String {
    format!("<w:r><w:t>{ch}</w:t></w:r>")
}

/// The XML of `story`, every field a reference to the clause, one in the
/// result of another in other code, each character a run of its own when
/// `split`.
fn paragraphs(story: &str, simple: bool, split: bool) -> String {
    let mut xml = String::from("<w:p>");
    let mut word = String::new();
    let flush = |word: &mut String, xml: &mut String| {
        if split {
            xml.extend(word.drain(..).map(text));
        } else if !word.is_empty() {
            xml.push_str(&format!("<w:r><w:t>{}</w:t></w:r>", std::mem::take(word)));
        }
    };
    let mut depth = 0;
    for ch in story.chars() {
        depth += i32::from("{<".contains(ch)) - i32::from("}>".contains(ch));
        let markup = match ch {
            '{' if simple && depth > 1 => r#"<w:fldSimple w:instr=" REF _Ref1 ">"#,
            '{' if simple => r#"<w:fldSimple w:instr=" REF _Ref1 \h ">"#,
            '}' if simple => "</w:fldSimple>",
            '{' if depth > 1 => {
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF _Ref1 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
            }
            '{' => {
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF _Ref1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
            }
            '<' => {
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK \l "_Ref1" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
            }
            '}' | '>' => r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            '[' => r#"<w:bookmarkStart w:id="7" w:name="_Ref7"/>"#,
            ']' => r#"<w:bookmarkEnd w:id="7"/>"#,
            '¶' => "</w:p><w:p>",
            _ => {
                word.push(ch);
                continue;
            }
        };
        flush(&mut word, &mut xml);
        xml.push_str(markup);
    }
    xml.strip_suffix("<w:p>").expect("a last mark").to_string()
}

fn open(place: Place, own: &str) -> common::Session {
    let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let clause = r#"<w:p><w:bookmarkStart w:id="1" w:name="_Ref1"/><w:r><w:t>対象</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#;
    let body = match place {
        Place::Body => own.to_string(),
        Place::Cell => format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{own}</w:tc></w:tr></w:tbl>"#
        ),
        Place::Note => {
            r#"<w:p><w:r><w:t>注</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#
                .to_string()
        }
    };
    let bytes = common::package(&format!("{clause}{body}{}", plain("以上")), &[]);
    let bytes = common::with_part(&bytes, "word/_rels/document.xml.rels", |xml| {
        xml.replace("</Relationships>", r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#)
    });
    let bytes = common::with_part(&bytes, "[Content_Types].xml", |xml| {
        xml.replace("</Types>", r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#)
    });
    let mut archive = zip::ZipWriter::new_append(std::io::Cursor::new(bytes)).expect("package");
    archive
        .start_file(
            "word/footnotes.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("part");
    let note = match place {
        Place::Note => own.to_string(),
        _ => plain("註"),
    };
    let notes = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="2">{note}</w:footnote></w:footnotes>"#
    );
    std::io::Write::write_all(&mut archive, notes.as_bytes()).expect("part");
    let bytes = archive.finish().expect("package").into_inner();
    common::Session::new(common::load(&bytes))
}

fn send(session: &mut common::Session, command: Value) -> Result<(), String> {
    let request = serde_json::from_value(json!({ "commands": [command] })).expect("command");
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .map_err(|error| format!("{error:?}"))?;
    Ok(())
}

fn part(session: &common::Session, place: Place) -> String {
    let name = match place {
        Place::Note => "word/footnotes.xml",
        _ => "word/document.xml",
    };
    common::part(&session.document.export_docx().expect("export"), name)
}

/// The story as saved, or why no reader could open it.
fn saved(xml: &str) -> Result<String, String> {
    /// A field that is begun: `None` in its code, and then what ends its result.
    type Open = Vec<(bool, Option<char>)>;
    fn walk(node: roxmltree::Node, open: &mut Open, out: &mut String) -> Result<(), String> {
        let attribute = |of: roxmltree::Node, name: &str| {
            let mut attributes = of.attributes();
            let found = attributes.find(|attribute| attribute.name() == name);
            found.map_or(String::new(), |attribute| attribute.value().to_string())
        };
        for child in node.children().filter(roxmltree::Node::is_element) {
            match child.tag_name().name() {
                "del" => {}
                "t" => out.push_str(child.text().unwrap_or("")),
                "bookmarkStart" if attribute(child, "name") == "_Ref7" => out.push('['),
                "bookmarkEnd" if attribute(child, "id") == "7" => out.push(']'),
                "fldSimple" => {
                    out.push('{');
                    walk(child, open, out)?;
                    out.push('}');
                }
                "p" => {
                    walk(child, open, out)?;
                    out.push('¶');
                }
                "instrText" => match open.last_mut() {
                    Some((is_link, None)) => {
                        *is_link |= child.text().unwrap_or("").contains("HYPERLINK");
                    }
                    _ => return Err(format!("code outside a field in {out}")),
                },
                "fldChar" => match (attribute(child, "fldCharType").as_str(), open.last_mut()) {
                    ("begin", _) => open.push((false, None)),
                    ("separate", Some((is_link, result @ None))) => {
                        let (start, end) = if *is_link { ('<', '>') } else { ('{', '}') };
                        *result = Some(end);
                        out.push(start);
                    }
                    ("end", Some((_, Some(end)))) => {
                        out.push(*end);
                        open.pop();
                    }
                    (kind, _) => return Err(format!("a stray {kind} behind {out}")),
                },
                _ => walk(child, open, out)?,
            }
        }
        Ok(())
    }
    let parsed = roxmltree::Document::parse(xml).map_err(|error| error.to_string())?;
    let mut out = String::new();
    let mut open = Vec::new();
    walk(parsed.root_element(), &mut open, &mut out)?;
    if !open.is_empty() {
        return Err(format!("a field without an end in {out}"));
    }
    Ok(out)
}

fn is_character(ch: &char) -> bool {
    !"{}<>[]".contains(*ch)
}

fn without_bookmark(story: &str) -> String {
    story.replace(['[', ']'], "")
}

/// `story` with its characters `start..end` replaced by `new`, as in Word: a
/// field goes when the selection holds it whole, `new` is what it shows when
/// that is all that is selected, in one paragraph, and otherwise it is beside
/// the field: behind one cut at its end, in front of one cut at its start. It
/// is beside a field too whose whole result it replaces when that holds another
/// field.
fn replaced(story: &str, start: usize, end: usize, new: &str) -> String {
    let story: Vec<char> = without_bookmark(story).chars().collect();
    let shown: Vec<char> = story.iter().copied().filter(is_character).collect();
    let is_one_paragraph = !shown[start..end].contains(&'¶');
    let mut out = String::new();
    replace_in(&story, 0, (start, end), new, is_one_paragraph, &mut out);
    out
}

/// A field right in a result or in the story, or a character of it, and the
/// numbers of its first character and of the one behind it.
struct Part<'a> {
    text: &'a [char],
    from: usize,
    to: usize,
    is_field: bool,
}

impl<'a> Part<'a> {
    /// The parts of `text`, whose first character is number `at`.
    fn all(mut text: &'a [char], mut at: usize) -> Vec<Self> {
        let mut parts = Vec::new();
        while let Some(first) = text.first() {
            let mut depth = 0;
            let len = 1
                + (text.iter())
                    .position(|ch| {
                        depth += i32::from("{<".contains(*ch)) - i32::from("}>".contains(*ch));
                        depth == 0
                    })
                    .expect("the end of a field");
            let (own, behind) = text.split_at(len);
            let to = at + own.iter().filter(|ch| is_character(ch)).count();
            parts.push(Self {
                text: own,
                from: at,
                to,
                is_field: !is_character(first),
            });
            (text, at) = (behind, to);
        }
        parts
    }

    fn result(&self) -> Vec<Self> {
        Self::all(&self.text[1..self.text.len() - 1], self.from)
    }

    /// Whether what replaces `start..end` is in the result of the field.
    fn keeps(&self, start: usize, end: usize, is_one_paragraph: bool) -> bool {
        if !self.is_field || start < self.from || self.to < end {
            return false;
        }
        let fields: Vec<Part> = (self.result().into_iter())
            .filter(|part| part.is_field)
            .collect();
        if (fields.iter()).any(|field| field.keeps(start, end, is_one_paragraph)) {
            return true;
        }
        let holds_one = (fields.iter()).any(|field| start <= field.from && field.to <= end);
        (start, end) != (self.from, self.to) || is_one_paragraph && !holds_one
    }

    /// Whether what replaces `start..end`, at the end of the result, is typed
    /// behind another field in it.
    fn ends_behind_a_field(&self, start: usize, end: usize) -> bool {
        self.is_field
            && self.result().iter().any(|part| {
                part.is_field && end == self.to && start <= part.from && part.to <= end
                    || part.ends_behind_a_field(start, end)
            })
    }
}

fn ends_behind_a_field(story: &str, start: usize, end: usize) -> bool {
    let story: Vec<char> = without_bookmark(story).chars().collect();
    let parts = Part::all(&story, 0);
    (parts.iter()).any(|part| part.ends_behind_a_field(start, end))
}

/// `story` with `new` behind the fields that it ends. Text at the end of what
/// a field shows, right behind another field in it, is saved in that field or
/// behind it: an update may only take it from inside.
fn behind_what_it_ends(story: &str, new: &str) -> String {
    let mut story = story.to_string();
    while let Some(at) = ['}', '>']
        .iter()
        .find_map(|mark| story.find(&format!("{new}{mark}")))
    {
        let mark = story.remove(at + new.len());
        story.insert(at, mark);
    }
    story
}

/// [`replaced`] for the story, or for what one of its fields shows, whose
/// first character is number `at` of the story.
fn replace_in(
    story: &[char],
    at: usize,
    (start, end): (usize, usize),
    new: &str,
    is_one_paragraph: bool,
    out: &mut String,
) {
    let parts = Part::all(story, at);
    let keeps = |part: &Part| !new.is_empty() && part.keeps(start, end, is_one_paragraph);
    let holder = parts.iter().position(keeps);
    let mut typed = holder.is_some();
    for (nth, part) in parts.iter().enumerate() {
        if part.from >= start && !typed {
            out.push_str(new);
            typed = true;
        }
        let goes = start <= part.from && part.to <= end;
        if part.is_field && (holder == Some(nth) || !goes) {
            let new = if holder == Some(nth) { new } else { "" };
            let (first, last) = (part.text[0], part.text[part.text.len() - 1]);
            let result = &part.text[1..part.text.len() - 1];
            out.push(first);
            replace_in(result, part.from, (start, end), new, is_one_paragraph, out);
            out.push(last);
        } else if !part.is_field && !goes {
            out.extend(part.text);
        }
    }
    if !typed {
        out.push_str(new);
    }
}

/// The bookmark of `story` is in `found` once, and around the characters it
/// was, of those left. It can go with the last of them. Text typed over its
/// start is in front of it.
fn check_bookmark(story: &str, start: usize, end: usize, found: &str) -> Result<(), String> {
    let split = |story: &str| {
        let (before, rest) = story.split_once('[')?;
        let (own, behind) = rest.split_once(']')?;
        let characters = |part: &str| part.chars().filter(is_character).collect::<Vec<_>>();
        (!format!("{before}{own}{behind}").contains(['[', ']']))
            .then(|| (characters(before), characters(own)))
    };
    let Some((before, own)) = split(story) else {
        return Ok(());
    };
    if start <= before.len() && before.len() + own.len() <= end && !found.contains(['[', ']']) {
        return Ok(());
    }
    let (_, found_own) = split(found).ok_or_else(|| format!("no whole bookmark in {found}"))?;
    let left = (before.len()..)
        .zip(&own)
        .filter(|(at, _)| !(start..end).contains(at));
    let own_left = (found_own.iter()).filter(|ch| story.contains(**ch));
    if !left.map(|(_, ch)| ch).eq(own_left) {
        return Err(format!("the bookmark is around other text in {found}"));
    }
    Ok(())
}

/// The paragraph and byte offset of character `at` of `story`.
fn position(story: &str, first: TextPosition, at: usize) -> TextPosition {
    let shown: Vec<char> = story.chars().filter(is_character).collect();
    let before = &shown[..at];
    let paragraph = before.iter().filter(|&&ch| ch == '¶').count();
    let offset: usize = (before.iter().rev())
        .take_while(|&&ch| ch != '¶')
        .map(|ch| ch.len_utf8())
        .sum();
    let opens = if paragraph == 0 { first.offset } else { 0 };
    TextPosition::new(first.paragraph + paragraph, opens + offset)
}

/// Where the story starts: a note's behind its number.
fn first_position(session: &common::Session) -> TextPosition {
    (0..session.document.paragraph_count())
        .find_map(|index| {
            let text = session.document.rendered_paragraph_text(index);
            Some(TextPosition::new(index, text.find('甲')?))
        })
        .expect("the story")
}

fn decided(session: &common::Session, place: Place, accept: bool) -> Result<String, String> {
    let mut session = common::Session::new(session.reopened());
    let kind = match accept {
        true => "accept_revisions",
        false => "reject_revisions",
    };
    send(&mut session, json!({ "type": kind }))?;
    saved(&part(&session, place))
}

/// Puts `new` in place of `start..end` and checks what is saved, undone,
/// accepted, rejected and left by an update.
fn check(
    (place, story, own): (Place, &str, &str),
    (start, end): (usize, usize),
    new: &str,
    recording: bool,
) -> Result<(), String> {
    let mut session = open(place, own);
    let before = saved(&part(&session, place))?;
    if recording {
        send(
            &mut session,
            json!({ "type": "start_change_tracking", "author": "甲" }),
        )?;
    }
    let original = part(&session, place);
    let first = first_position(&session);
    let (from, to) = (position(story, first, start), position(story, first, end));
    session.selection = Some(SelectionRange::new(from, to));
    send(
        &mut session,
        json!({
            "type": "replace_range", "text": new,
            "start_paragraph": from.paragraph, "start_offset": from.offset,
            "end_paragraph": to.paragraph, "end_offset": to.offset,
        }),
    )?;
    let wanted = before.replacen(story, &replaced(story, start, end, new), 1);
    let is_beside_a_field = !new.is_empty() && ends_behind_a_field(story, start, end);
    let text = |story: &str| match without_bookmark(story) {
        story if is_beside_a_field => behind_what_it_ends(&story, new),
        story => story,
    };
    let same = |step: &str, found: Result<String, String>, wanted: &str| match found {
        Ok(found) if text(&found) == text(wanted) => {
            let (start, end) = if wanted == before {
                (0, 0)
            } else {
                (start, end)
            };
            check_bookmark(story, start, end, &found).map_err(|error| format!("{step}: {error}"))
        }
        found => Err(format!("{step}: {found:?}, not {wanted:?}")),
    };
    if recording {
        same("accepted", decided(&session, place, true), &wanted)?;
        same("rejected", decided(&session, place, false), &before)?;
    } else {
        same("saved", saved(&part(&session, place)), &wanted)?;
        if !new.is_empty() {
            let caret = session.selection.expect("caret").focus;
            let shown = session.document.rendered_paragraph_text(caret.paragraph);
            if !shown[..caret.offset].ends_with(new) {
                return Err(format!("the caret is at {} of {shown}", caret.offset));
            }
        }
        let mut updated = common::Session::new(session.reopened());
        updated.run(Box::new(FieldCommand::update(
            FieldScope::Document,
            FieldEnvironment::default(),
        )));
        let kept = saved(&part(&updated, place))?;
        // An update leaves what a link shows.
        let outside = |story: &str| {
            let mut depth = 0;
            (without_bookmark(story).chars())
                .filter(|ch| {
                    match ch {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => return depth == 0,
                    }
                    false
                })
                .collect::<String>()
        };
        if !is_beside_a_field && outside(&kept) != outside(&wanted) {
            return Err(format!("updated: {kept:?} from {wanted:?}"));
        }
    }
    session.undo();
    if part(&session, place) != original {
        return Err(format!("undone: {:?}", saved(&part(&session, place))));
    }
    session.redo();
    if !recording {
        same("redone", saved(&part(&session, place)), &wanted)?;
    }
    Ok(())
}

fn check_every_selection(place: Place, new: &str) {
    let mut failures = Vec::new();
    let mut cases = 0;
    for (story, simple, split) in [
        (AROUND_A_FIELD, false, false),
        (AROUND_A_FIELD, true, false),
        (IN_A_RESULT, false, false),
        (IN_A_RESULT, true, false),
        (INTO_A_RESULT, false, false),
        (INTO_A_RESULT, true, false),
        (ACROSS, false, false),
        (ACROSS, false, true),
        (ACROSS, true, false),
        (ACROSS, true, true),
        (SIDE_BY_SIDE, false, false),
        (SIDE_BY_SIDE, true, false),
        (OVER_PARAGRAPHS, false, false),
        (OVER_PARAGRAPHS, false, true),
        (FROM_A_PARAGRAPH_ON, false, false),
        (IN_A_LINK, false, false),
        (IN_A_LINK, false, true),
        (IN_A_LINK, true, false),
        (IN_A_REFERENCE, false, false),
        (NESTED_OVER_PARAGRAPHS, false, false),
    ] {
        let own = paragraphs(story, simple, split);
        // The mark of the last paragraph stays.
        let len = story.chars().filter(is_character).count() - 1;
        for (start, end) in
            (0..len).flat_map(|start| (start + 1..=len).map(move |end| (start, end)))
        {
            for recording in [false, true] {
                // Not checked: a recorded deletion in a link that holds a field.
                if recording && story == IN_A_LINK {
                    continue;
                }
                // Nor two selections whose text stays, in another place: with
                // the simple field that holds its end, a bookmark goes on to
                // the text behind; in a note, what replaces the end of a
                // nested field over paragraphs is recorded behind that.
                let is_elsewhere = match (start, end, recording) {
                    (0, 4, false) => story == INTO_A_RESULT && simple,
                    (6, 7, true) => story == NESTED_OVER_PARAGRAPHS && place == Place::Note,
                    _ => false,
                };
                if is_elsewhere && !new.is_empty() {
                    continue;
                }
                cases += 1;
                if let Err(error) = check((place, story, &own), (start, end), new, recording) {
                    failures.push(format!(
                        "{place:?} {story} simple={simple} split={split} {start}..{end} recording={recording}: {error}"
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {cases}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn text_typed_over_a_field_edge_is_outside_the_field() {
    check_every_selection(Place::Body, "新");
}

#[test]
fn text_typed_over_a_field_edge_in_a_cell_is_outside_the_field() {
    check_every_selection(Place::Cell, "新");
}

#[test]
fn text_typed_over_a_field_edge_in_a_note_is_outside_the_field() {
    check_every_selection(Place::Note, "新");
}

#[test]
fn a_deletion_over_a_field_edge_leaves_a_whole_field() {
    check_every_selection(Place::Body, "");
}

#[test]
fn a_deletion_over_a_field_edge_in_a_cell_leaves_a_whole_field() {
    check_every_selection(Place::Cell, "");
}

#[test]
fn a_deletion_over_a_field_edge_in_a_note_leaves_a_whole_field() {
    check_every_selection(Place::Note, "");
}

/// Only the reading of the file is checked here: the cases above rest on it.
#[test]
fn half_a_field_is_not_read_as_a_whole_one() {
    let half = r#"<w:p xmlns:w="w"><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#;
    assert!(saved(half).is_err());
    assert_eq!(
        replaced(ACROSS, 2, 5, "新"),
        "甲{丙}新{辛壬癸}子¶丑{寅卯辰}巳¶"
    );
    assert_eq!(
        replaced(ACROSS, 0, 2, "新"),
        "新{丁戊}己{辛壬癸}子¶丑{寅卯辰}巳¶"
    );
    assert_eq!(
        replaced(ACROSS, 1, 4, "新"),
        "甲{新}己{辛壬癸}子¶丑{寅卯辰}巳¶"
    );
    assert_eq!(
        replaced(SIDE_BY_SIDE, 2, 5, "新"),
        "甲{丙}新{壬癸}子¶{寅卯辰}¶"
    );
}

/// A letter typed over the same letter is a typed one too: left in the
/// field, the next update could take it away.
#[test]
fn letters_typed_again_over_a_field_edge_are_outside_the_field() {
    for (start, end, new) in [
        (3, 5, "戊続"),
        (3, 5, "戊己"),
        (2, 6, "丁新"),
        (0, 2, "新丙"),
        (4, 6, "新辛"),
        (2, 6, "丁辛"),
    ] {
        for place in [Place::Body, Place::Cell, Place::Note] {
            for simple in [false, true] {
                for recording in [false, true] {
                    let own = paragraphs(ACROSS, simple, false);
                    check((place, ACROSS, &own), (start, end), new, recording).unwrap_or_else(
                        |error| {
                            panic!("{place:?} {start}..{end} {new} simple={simple} recording={recording}: {error}")
                        },
                    );
                }
            }
        }
    }
}

/// A bookmark whose start goes with the selection starts behind what is
/// typed, as where no field is cut. The reference would show the new text a
/// second time otherwise.
#[test]
fn text_typed_over_a_bookmark_start_and_a_field_edge_is_in_front_of_both() {
    let clause = r#"<w:bookmarkStart w:id="7" w:name="_Ref7"/><w:r><w:t>保持</w:t></w:r><w:bookmarkEnd w:id="7"/>"#;
    let field = |text: &str| {
        paragraphs(&format!("{{{text}}}¶"), false, false)
            .replace("<w:p>", "")
            .replace("</w:p>", "")
    };
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    for (story, start, end) in [
        // From a result over the start of the next clause.
        (
            format!(
                "<w:p>{}{}</w:p><w:p>{clause}</w:p>",
                run("甲"),
                field("乙丙")
            ),
            (0, 6),
            (1, 3),
        ),
        (
            format!(
                "<w:p>{}{}{}{clause}</w:p>",
                run("甲"),
                field("乙丙"),
                run("丁")
            ),
            (0, 6),
            (0, 15),
        ),
        // From in front of a clause into the reference it starts with.
        (
            format!(
                r#"<w:p>{}<w:bookmarkStart w:id="7" w:name="_Ref7"/>{}{}<w:bookmarkEnd w:id="7"/></w:p>"#,
                run("甲乙"),
                field("丙丁"),
                run("持")
            ),
            (0, 3),
            (0, 9),
        ),
    ] {
        let mut session = open(Place::Body, &story);
        send(
            &mut session,
            json!({
                "type": "replace_range", "text": "新",
                "start_paragraph": 1 + start.0, "start_offset": start.1,
                "end_paragraph": 1 + end.0, "end_offset": end.1,
            }),
        )
        .expect("typed");
        let xml = session.xml();
        let typed = xml.find("新").expect("the text");
        let bookmark = xml.find(r#"w:name="_Ref7""#).expect("the bookmark");
        assert!(typed < bookmark, "{xml}");
        assert!(!xml[bookmark..].contains("新"), "{xml}");
        assert!(
            xml[..typed]
                .matches("fldCharType")
                .count()
                .is_multiple_of(3),
            "{xml}"
        );
    }
}

/// A field in the result of another: what is typed is outside both.
#[test]
fn text_typed_behind_a_field_in_a_result_is_outside_both() {
    let story = "甲{乙{丙}丁}戊¶己{庚}辛¶子¶";
    let mut failures = Vec::new();
    for simple in [false, true] {
        for recording in [false, true] {
            // From 丙, 丁 or behind both fields, to the end of a paragraph
            // or into the next one.
            for (start, end, wanted) in [
                (2, 5, "甲{乙}新¶己{庚}辛¶子¶"),
                (3, 5, "甲{乙{丙}}新¶己{庚}辛¶子¶"),
                (4, 5, "甲{乙{丙}丁}新¶己{庚}辛¶子¶"),
                (3, 7, "甲{乙{丙}}新{庚}辛¶子¶"),
                (4, 7, "甲{乙{丙}丁}新{庚}辛¶子¶"),
                (4, 8, "甲{乙{丙}丁}新辛¶子¶"),
                (4, 9, "甲{乙{丙}丁}新¶子¶"),
                (4, 10, "甲{乙{丙}丁}新子¶"),
            ] {
                let mut session = open(Place::Body, &paragraphs(story, simple, false));
                let before = part(&session, Place::Body);
                if recording {
                    let track = json!({ "type": "start_change_tracking", "author": "甲" });
                    send(&mut session, track).expect("tracking");
                }
                let first = first_position(&session);
                let (from, to) = (position(story, first, start), position(story, first, end));
                let typed = send(
                    &mut session,
                    json!({
                        "type": "replace_range", "text": "新",
                        "start_paragraph": from.paragraph, "start_offset": from.offset,
                        "end_paragraph": to.paragraph, "end_offset": to.offset,
                    }),
                );
                let found = typed.and_then(|()| match recording {
                    true => decided(&session, Place::Body, true),
                    false => saved(&part(&session, Place::Body)),
                });
                if !(found.as_ref()).is_ok_and(|found| found.contains(wanted)) {
                    failures.push(format!(
                        "simple={simple} recording={recording} {start}..{end}: {found:?}, not {wanted}"
                    ));
                }
                if recording {
                    let rejected = decided(&session, Place::Body, false);
                    if rejected != saved(&before) {
                        failures.push(format!("simple={simple} {start}..{end}: {rejected:?}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A comment's mark in front of the selection is not the code of a field.
#[test]
fn text_typed_between_a_comment_mark_and_a_field_is_in_no_field() {
    for simple in [false, true] {
        let mark = r#"<w:commentRangeStart w:id="3"/><w:commentRangeEnd w:id="3"/><w:r><w:commentReference w:id="3"/></w:r>"#;
        let own = paragraphs("乙¶丙{丁戊}己¶", simple, false);
        let own = own.replacen("<w:p>", &format!("<w:p>{mark}"), 1);
        let mut session = open(Place::Body, &own);
        send(
            &mut session,
            json!({
                "type": "replace_range", "text": "新",
                "start_paragraph": 1, "start_offset": 0, "end_paragraph": 2, "end_offset": 3,
            }),
        )
        .expect("typed");
        let found = saved(&part(&session, Place::Body)).expect("saved");
        assert!(found.contains("¶新{丁戊}己¶"), "simple={simple} {found}");
    }
}

/// Text typed over the text right in front of a link that nothing else is in
/// front of is no part of the link.
#[test]
fn text_typed_over_the_start_of_a_paragraph_is_in_front_of_its_link() {
    let element = r#"<w:hyperlink w:anchor="_Ref1"><w:r><w:t>丙丁</w:t></w:r></w:hyperlink>"#;
    let field = paragraphs("{丙丁}¶", false, false)
        .replace("<w:p>", "")
        .replace("</w:p>", "")
        .replace(r" REF _Ref1 \h ", r#" HYPERLINK \l "_Ref1" "#);
    let simple = r#"<w:fldSimple w:instr=" HYPERLINK \l &quot;_Ref1&quot; "><w:r><w:t>丙丁</w:t></w:r></w:fldSimple>"#;
    let (whole, split) = (
        "<w:r><w:t>甲乙</w:t></w:r>".to_string(),
        text('甲') + &text('乙'),
    );
    let mut failures = Vec::new();
    for link in [element, field.as_str(), simple] {
        for front in [&whole, &split] {
            for place in [Place::Body, Place::Cell, Place::Note] {
                // Over both letters, the first, one typed again, and in two
                // steps, as a paste does.
                for (end, new, wanted, in_steps) in [
                    (2, "新", "新", false),
                    (1, "新", "新乙", false),
                    (2, "新乙", "新乙", false),
                    (2, "新", "新", true),
                ] {
                    for recording in [false, true] {
                        let own = format!("<w:p>{front}{link}<w:r><w:t>戊</w:t></w:r></w:p>");
                        let mut session = open(place, &own);
                        let original = part(&session, place);
                        if recording {
                            let track = json!({ "type": "start_change_tracking", "author": "甲" });
                            send(&mut session, track).expect("tracking");
                        }
                        let at = first_position(&session);
                        let replace = |text: &str, from: usize, to: usize| {
                            json!({
                                "type": "replace_range", "text": text,
                                "start_paragraph": at.paragraph, "start_offset": from,
                                "end_paragraph": at.paragraph, "end_offset": to,
                            })
                        };
                        let to = at.offset + end * 3;
                        let typed = if in_steps {
                            send(&mut session, replace("", at.offset, to)).expect("deleted");
                            let caret = session.selection.expect("caret").focus.offset;
                            send(&mut session, replace(new, caret, caret))
                        } else {
                            send(&mut session, replace(new, at.offset, to))
                        };
                        let mut accepted = common::Session::new(session.reopened());
                        if recording {
                            send(&mut accepted, json!({ "type": "accept_revisions" }))
                                .expect("accepted");
                        }
                        let found = texts_and_links(&part(&accepted, place));
                        let wanted = [
                            (wanted.into(), false),
                            ("丙丁".into(), true),
                            ("戊".into(), false),
                        ];
                        if typed.is_err() || !found.windows(3).any(|found| *found == wanted) {
                            failures.push(format!(
                                "{place:?} recording={recording} in_steps={in_steps} {end} {new} {link}: {typed:?} {found:?}"
                            ));
                        }
                        (0..1 + usize::from(in_steps)).for_each(|_| session.undo());
                        if !recording && part(&session, place) != original {
                            failures.push(format!("{place:?} {end} {new} {link}: undone"));
                        }
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Text over a part of a link is the link's, also where the link opens the
/// paragraph.
#[test]
fn text_typed_over_a_part_of_a_link_stays_in_the_link() {
    let link = r#"<w:hyperlink w:anchor="_Ref1"><w:r><w:t>丙丁戊</w:t></w:r></w:hyperlink>"#;
    let mut failures = Vec::new();
    for before in ["", "甲"] {
        for place in [Place::Body, Place::Cell, Place::Note] {
            for (from, to, wanted) in [
                (0, 2, "新戊"),
                (0, 3, "新"),
                (1, 3, "丙新"),
                (1, 2, "丙新戊"),
            ] {
                for recording in [false, true] {
                    let front: String = before.chars().map(text).collect();
                    let own = format!("<w:p>{front}{link}<w:r><w:t>己</w:t></w:r></w:p>");
                    let mut session = open(place, &own);
                    if recording {
                        let track = json!({ "type": "start_change_tracking", "author": "甲" });
                        send(&mut session, track).expect("tracking");
                    }
                    let (paragraph, start) = (0..session.document.paragraph_count())
                        .find_map(|index| {
                            let text = session.document.rendered_paragraph_text(index);
                            Some((index, text.find("丙丁戊")?))
                        })
                        .expect("the link");
                    let typed = send(
                        &mut session,
                        json!({
                            "type": "replace_range", "text": "新",
                            "start_paragraph": paragraph, "start_offset": start + from * 3,
                            "end_paragraph": paragraph, "end_offset": start + to * 3,
                        }),
                    );
                    let mut accepted = common::Session::new(session.reopened());
                    if recording {
                        send(&mut accepted, json!({ "type": "accept_revisions" }))
                            .expect("accepted");
                    }
                    let found = texts_and_links(&part(&accepted, place));
                    let wanted = [(wanted.into(), true), ("己".into(), false)];
                    if typed.is_err() || !found.windows(2).any(|found| *found == wanted) {
                        failures.push(format!(
                            "{place:?} {before:?} {from}..{to} recording={recording}: {typed:?} {found:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The text of a part, in stretches with whether a link shows them.
fn texts_and_links(xml: &str) -> Vec<(String, bool)> {
    let parsed = roxmltree::Document::parse(xml).expect("xml");
    let mut depth = 0;
    let mut found: Vec<(String, bool)> = Vec::new();
    for node in parsed.descendants().filter(roxmltree::Node::is_element) {
        let kind = |name: &str| {
            (node.attributes().find(|own| own.name() == name)).map_or("", |own| own.value())
        };
        match node.tag_name().name() {
            "fldChar" if kind("fldCharType") == "begin" => depth += 1,
            "fldChar" if kind("fldCharType") == "end" => depth -= 1,
            "p" => found.push((String::new(), false)),
            "t" => {
                let in_link = depth > 0
                    || (node.ancestors())
                        .any(|own| matches!(own.tag_name().name(), "hyperlink" | "fldSimple"));
                let text = node.text().unwrap_or("");
                match found.last_mut() {
                    Some((before, own)) if *own == in_link => before.push_str(text),
                    _ => found.push((text.to_string(), in_link)),
                }
            }
            _ => {}
        }
    }
    found
}

/// A caret behind a field whose result ends with another field is behind
/// both: in the outer result, the next update would take the text away.
#[test]
fn text_typed_behind_a_field_that_ends_with_a_field_is_outside_both() {
    let complex = |inner: &str| {
        let own = paragraphs("{・}¶", false, false);
        (own.replace("<w:p>", "").replace("</w:p>", "")).replace(&text('・'), inner)
    };
    let simple =
        |inner: &str| format!(r#"<w:fldSimple w:instr=" REF _Ref1 \h ">{inner}</w:fldSimple>"#);
    let kinds: [&dyn Fn(&str) -> String; 2] = [&complex, &simple];
    let mut failures = Vec::new();
    for (outer, outer_name) in kinds.iter().zip(["complex", "simple"]) {
        for (inner, inner_name) in kinds.iter().zip(["complex", "simple"]) {
            // With text in front of the inner field, or nothing.
            for front in ["乙", ""] {
                let shown = (front.chars().map(text)).collect::<String>() + &inner(&text('丙'));
                let deeper = inner(&(shown.clone()));
                for (fields, before) in [
                    (outer(&shown), format!("甲{{{front}{{丙}}}}")),
                    (outer(&deeper), format!("甲{{{{{front}{{丙}}}}}}")),
                ] {
                    for behind in ["丁", ""] {
                        for place in [Place::Body, Place::Cell, Place::Note] {
                            for recording in [false, true] {
                                let rest: String = behind.chars().map(text).collect();
                                let own = format!("<w:p>{}{fields}{rest}</w:p>", text('甲'));
                                let mut session = open(place, &own);
                                let original = part(&session, place);
                                if recording {
                                    let track =
                                        json!({ "type": "start_change_tracking", "author": "甲" });
                                    send(&mut session, track).expect("tracking");
                                }
                                let first = first_position(&session);
                                let at = first.offset + 3 * (2 + front.chars().count());
                                let typed = send(
                                    &mut session,
                                    json!({
                                        "type": "replace_range", "text": "新",
                                        "start_paragraph": first.paragraph, "start_offset": at,
                                        "end_paragraph": first.paragraph, "end_offset": at,
                                    }),
                                );
                                let found = typed.and_then(|()| saved(&part(&session, place)));
                                let wanted = format!("{before}新{behind}¶");
                                if !(found.as_ref()).is_ok_and(|found| found.contains(&wanted)) {
                                    failures.push(format!(
                                        "{outer_name} {inner_name} {place:?} recording={recording}: {found:?}, not {wanted}"
                                    ));
                                }
                                session.undo();
                                if !recording && part(&session, place) != original {
                                    failures.push(format!("{place:?} {wanted}: undone"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A host that pastes blocks has the engine put a text where they go, in a
/// copy: it is where typing puts it, or takes the place of the field when the
/// blocks would break its result apart.
#[test]
fn text_put_over_a_selection_in_a_copy_is_where_typing_puts_it() {
    let mut failures = Vec::new();
    for story in [ACROSS, OVER_PARAGRAPHS, IN_A_LINK, IN_A_RESULT] {
        let own = paragraphs(story, false, false);
        let len = story.chars().filter(is_character).count() - 1;
        let session = open(Place::Body, &own);
        let before = part(&session, Place::Body);
        let first = first_position(&session);
        for (start, end) in
            (0..len).flat_map(|start| (start + 1..=len).map(move |end| (start, end)))
        {
            for breaks_line in [false, true] {
                let range =
                    SelectionRange::new(position(story, first, start), position(story, first, end));
                let copy = copy_with_text_over(&session.document, range, "新", breaks_line)
                    .expect("a copy")
                    .expect("one container");
                let copy = common::part(&copy.export_docx().expect("export"), "word/document.xml");
                let typed = replaced(story, start, end, "新");
                // Blocks at the edge of a result would break it apart.
                let raw = without_bookmark(story);
                let shown: Vec<_> = (raw.char_indices())
                    .filter(|(_, ch)| is_character(ch))
                    .collect();
                let (first_at, (last_at, last)) = (shown[start].0, shown[end - 1]);
                let selected = &raw[first_at..last_at + last.len_utf8()];
                let is_in_one = !selected.contains(['{', '}', '<', '>', '¶']);
                let wanted = match breaks_line && is_in_one {
                    true => ["{}", "<>"].iter().fold(typed, |typed, marks| {
                        let (open, close) = marks.split_at(1);
                        typed
                            .replace(&format!("{open}新{close}"), "新")
                            .replace(&format!("{open}新"), &format!("新{open}"))
                            .replace(&format!("新{close}"), &format!("{close}新"))
                    }),
                    false => typed,
                };
                let found = saved(&copy);
                let is_whole = check_bookmark(story, start, end, found.as_deref().unwrap_or(""));
                let is_beside = ends_behind_a_field(story, start, end);
                let text = |story: &str| match is_beside {
                    true => behind_what_it_ends(story, "新"),
                    false => story.to_string(),
                };
                let (found, wanted) = (
                    found.map(|found| text(&without_bookmark(&found))),
                    text(&wanted),
                );
                if !(found.as_ref()).is_ok_and(|found| found.contains(&wanted))
                    || story.contains('[') && is_whole.is_err()
                {
                    failures.push(format!(
                        "{story} {start}..{end} breaks={breaks_line}: {found:?}, not {wanted}"
                    ));
                }
            }
        }
        assert_eq!(part(&session, Place::Body), before);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The host records the blocks it puts there by comparing the documents: a
/// copy with changes of its own would have them recorded twice.
#[test]
fn a_copy_with_a_text_over_a_selection_records_no_change() {
    let mut session = open(Place::Body, &paragraphs(ACROSS, false, false));
    let first = first_position(&session);
    let range = SelectionRange::new(position(ACROSS, first, 0), position(ACROSS, first, 3));
    let copied = |session: &common::Session| {
        copy_with_text_over(&session.document, range, "新", false)
            .expect("a copy")
            .expect("one container")
            .export_docx()
            .expect("export")
    };
    let plain = common::part(&copied(&session), "word/document.xml");
    let track = json!({ "type": "start_change_tracking", "author": "甲" });
    send(&mut session, track).expect("tracking");
    let copy = copied(&session);
    assert_eq!(common::part(&copy, "word/document.xml"), plain);
    assert!(common::part(&copy, "word/settings.xml").contains("trackRevisions"));
    assert!(session.document.revision_session().is_some());
}
