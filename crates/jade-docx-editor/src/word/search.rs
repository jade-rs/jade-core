//! 検索と置換's オプション: everything Word's Find and Replace dialog does
//! beyond the find bar's match case and whole words (`word::find`).
//!
//! - ワイルドカードを使用する: Word's own syntax — `?` `*` `[a-z]` `[!a]`
//!   `{n}` `{n,}` `{n,m}` `@` `<` `>` `( )` `\` — and `\1`…`\9` in the
//!   replacement;
//! - 特殊文字: `^p` `^t` `^l` `^m` `^n` `^#` `^$` `^?` `^w` `^s` `^~` `^+`
//!   `^=` `^-` `^^` `^nnn`, and `^&` (what was found) in the replacement;
//! - 書式 and スタイル to find, and to give what replaces it;
//! - 検索方向 (下へ, 上へ, すべて) and 検索する場所 (メイン文書, 脚注,
//!   選択範囲);
//! - 接頭辞に一致する, 接尾辞に一致する, 句読点を無視する, 空白文字を無視
//!   する, 半角と全角を区別する, ひらがなとカタカナを区別する.
//!
//! The document is searched as one text with each paragraph mark a `\r`,
//! so a pattern can run across paragraphs as Word's can. It reads what the
//! view shows: a match runs across a deletion the view hides, and none is in
//! one.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::document::RunProperties;
use crate::word_document::WordDocument;
use jade_docx_headless_api::HeadlessCommand;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

use super::{Position, ShownText, WordSession, NOTE_MARK, OBJECT};

/// Which way 次を検索 goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Down,
    Up,
    All,
}

/// 検索する場所.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// メイン文書: the body and its text boxes.
    #[default]
    Main,
    /// 脚注と文末脚注.
    Notes,
    /// 選択範囲.
    Selection,
}

/// The formatting to find, or to give the replacement: each field set is a
/// condition (or a change); the rest are left alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormatFilter {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    /// `RRGGBB`.
    pub color: Option<String>,
    /// A highlight name, or `none` for text without one, `any` for any.
    pub highlight: Option<String>,
    /// A paragraph or character style's id.
    pub style: Option<String>,
}

impl FormatFilter {
    pub fn is_empty(&self) -> bool {
        *self == FormatFilter::default()
    }

    /// Whether a character with `run` properties in a paragraph of style
    /// `paragraph_style` meets every condition.
    pub fn matches(&self, run: Option<&RunProperties>, paragraph_style: Option<&str>) -> bool {
        let flag = |value: Option<bool>| value.unwrap_or(false);
        if let Some(bold) = self.bold {
            if flag(run.and_then(|run| run.bold)) != bold {
                return false;
            }
        }
        if let Some(italic) = self.italic {
            if flag(run.and_then(|run| run.italic)) != italic {
                return false;
            }
        }
        if let Some(underline) = self.underline {
            if flag(run.and_then(|run| run.underline)) != underline {
                return false;
            }
        }
        if let Some(family) = &self.font_family {
            let actual = run.and_then(|run| {
                run.font_family.as_deref().or_else(|| {
                    run.fonts
                        .as_ref()
                        .and_then(|fonts| fonts.east_asia.as_deref())
                })
            });
            if actual.is_none_or(|actual: &str| !actual.eq_ignore_ascii_case(family)) {
                return false;
            }
        }
        if let Some(size) = self.font_size {
            if run
                .and_then(|run| run.font_size)
                .is_none_or(|actual: f32| (actual - size).abs() > 0.01)
            {
                return false;
            }
        }
        if let Some(color) = &self.color {
            if run
                .and_then(|run| run.color.as_deref())
                .is_none_or(|actual: &str| {
                    !actual.trim_start_matches('#').eq_ignore_ascii_case(color)
                })
            {
                return false;
            }
        }
        if let Some(highlight) = &self.highlight {
            let actual = run
                .and_then(|run| run.highlight.as_deref())
                .filter(|value| *value != "none");
            let ok = match highlight.as_str() {
                "none" => actual.is_none(),
                "any" => actual.is_some(),
                wanted => actual.is_some_and(|actual: &str| actual.eq_ignore_ascii_case(wanted)),
            };
            if !ok {
                return false;
            }
        }
        if let Some(style) = &self.style {
            let character = run.and_then(|run| run.style.as_deref());
            if character != Some(style.as_str()) && paragraph_style != Some(style.as_str()) {
                return false;
            }
        }
        true
    }

    /// The commands that give `start..end` this formatting.
    pub fn commands(
        &self,
        start: Position,
        end: Position,
        paragraph_style: bool,
    ) -> Vec<HeadlessCommand> {
        let (sp, so, ep, eo) = (start.0, start.1, end.0, end.1);
        let mut commands = Vec::new();
        if let Some(enabled) = self.bold {
            commands.push(HeadlessCommand::ApplyBold {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                enabled,
            });
        }
        if let Some(enabled) = self.italic {
            commands.push(HeadlessCommand::ApplyItalic {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                enabled,
            });
        }
        if let Some(enabled) = self.underline {
            commands.push(HeadlessCommand::ApplyUnderline {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                kind: None,
                enabled,
            });
        }
        if let Some(family) = &self.font_family {
            commands.push(HeadlessCommand::SetFontFamily {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                font_family: family.clone(),
            });
        }
        if let Some(size) = self.font_size {
            commands.push(HeadlessCommand::SetFontSize {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                font_size: size,
            });
        }
        if let Some(color) = &self.color {
            commands.push(HeadlessCommand::SetFontColor {
                start_paragraph: sp,
                start_offset: so,
                end_paragraph: ep,
                end_offset: eo,
                color: color.clone(),
            });
        }
        if let Some(highlight) = &self.highlight {
            if highlight != "any" {
                commands.push(HeadlessCommand::SetHighlightColor {
                    start_paragraph: sp,
                    start_offset: so,
                    end_paragraph: ep,
                    end_offset: eo,
                    color: highlight.clone(),
                });
            }
        }
        if let Some(style) = &self.style {
            commands.push(if paragraph_style {
                HeadlessCommand::SetParagraphStyle {
                    start_paragraph: sp,
                    end_paragraph: ep,
                    style_id: Some(style.clone()),
                }
            } else {
                HeadlessCommand::SetCharacterStyle {
                    start_paragraph: sp,
                    start_offset: so,
                    end_paragraph: ep,
                    end_offset: eo,
                    style_id: Some(style.clone()),
                }
            });
        }
        commands
    }
}

/// Everything 検索と置換's オプション can say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub wildcards: bool,
    /// 接頭辞に一致する: the match starts a word.
    pub match_prefix: bool,
    /// 接尾辞に一致する: the match ends a word.
    pub match_suffix: bool,
    /// 半角と全角を区別する: Ａ does not find A.
    pub match_width: bool,
    /// ひらがなとカタカナを区別する: カナ does not find かな.
    pub match_kana: bool,
    pub ignore_punctuation: bool,
    pub ignore_whitespace: bool,
    pub direction: Direction,
    pub scope: Scope,
    /// 書式: what the found text must look like.
    pub format: FormatFilter,
    /// 置換後の文字列's 書式.
    pub replace_format: FormatFilter,
}

// ---- the pattern ---------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Digit,
    Letter,
    White,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Char(char),
    Any,
    Class(Class),
    Set(Vec<(char, char)>, bool),
    WordStart,
    WordEnd,
    Group(usize, Vec<Node>),
    Repeat(Box<Node>, usize, Option<usize>),
    /// `*`: any string, as short as will do.
    Lazy,
}

/// A pattern Word's syntax could not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError(pub String);

/// The character a `^` code stands for in either field.
fn special_char(code: char) -> Option<char> {
    Some(match code {
        'p' => '\r',
        't' => '\t',
        'l' => '\n',
        'm' => '\u{000C}',
        'n' => '\u{000E}',
        's' => '\u{00A0}',
        '~' => '\u{2011}',
        '-' => '\u{00AD}',
        '+' => '—',
        '=' => '–',
        '^' => '^',
        _ => return None,
    })
}

/// `^nnn`: the character of that decimal code (13 is a paragraph mark).
fn numbered_char(chars: &[char], at: &mut usize) -> Option<char> {
    let start = *at;
    while *at < chars.len() && chars[*at].is_ascii_digit() && *at - start < 5 {
        *at += 1;
    }
    if *at == start {
        return None;
    }
    let code: u32 = chars[start..*at].iter().collect::<String>().parse().ok()?;
    Some(match code {
        13 => '\r',
        11 => '\n',
        12 => '\u{000C}',
        14 => '\u{000E}',
        code => char::from_u32(code)?,
    })
}

/// The `^` code at `chars[*at]` (after the caret), as a node.
fn caret_code(chars: &[char], at: &mut usize) -> Result<Node, PatternError> {
    let Some(&code) = chars.get(*at) else {
        return Err(PatternError("^ at the end".to_string()));
    };
    if code.is_ascii_digit() {
        return numbered_char(chars, at)
            .map(Node::Char)
            .ok_or_else(|| PatternError("^ code".to_string()));
    }
    *at += 1;
    Ok(match code {
        '#' => Node::Class(Class::Digit),
        '$' => Node::Class(Class::Letter),
        '?' => Node::Any,
        'w' => Node::Repeat(Box::new(Node::Class(Class::White)), 1, None),
        code => Node::Char(
            special_char(code).ok_or_else(|| PatternError(format!("^{code} is not a code")))?,
        ),
    })
}

/// A plain query (no wildcards): its characters and `^` codes.
fn compile_plain(query: &str) -> Result<Vec<Node>, PatternError> {
    let chars: Vec<char> = query.chars().collect();
    let mut nodes = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        at += 1;
        if ch == '^' {
            nodes.push(caret_code(&chars, &mut at)?);
        } else {
            nodes.push(Node::Char(ch));
        }
    }
    Ok(nodes)
}

/// A wildcard query, in Word's syntax.
fn compile_wildcards(query: &str) -> Result<(Vec<Node>, usize), PatternError> {
    let chars: Vec<char> = query.chars().collect();
    let mut at = 0;
    let mut groups = 0;
    let nodes = sequence(&chars, &mut at, &mut groups, false)?;
    if at < chars.len() {
        return Err(PatternError("unbalanced )".to_string()));
    }
    Ok((nodes, groups))
}

fn sequence(
    chars: &[char],
    at: &mut usize,
    groups: &mut usize,
    in_group: bool,
) -> Result<Vec<Node>, PatternError> {
    let mut nodes: Vec<Node> = Vec::new();
    while *at < chars.len() {
        let ch = chars[*at];
        *at += 1;
        let node = match ch {
            ')' if in_group => return Ok(nodes),
            ')' => return Err(PatternError("unbalanced )".to_string())),
            '(' => {
                *groups += 1;
                let index = *groups;
                let inner = sequence(chars, at, groups, true)?;
                if chars.get(*at - 1) != Some(&')') {
                    return Err(PatternError("unbalanced (".to_string()));
                }
                Node::Group(index, inner)
            }
            '?' => Node::Any,
            '*' => Node::Lazy,
            '<' => Node::WordStart,
            '>' => Node::WordEnd,
            '\\' => Node::Char(
                *chars
                    .get(*at)
                    .ok_or_else(|| PatternError("\\ at the end".to_string()))
                    .inspect(|_| *at += 1)?,
            ),
            '^' => caret_code(chars, at)?,
            '[' => set(chars, at)?,
            '@' => {
                let previous = nodes
                    .pop()
                    .ok_or_else(|| PatternError("@ with nothing before it".to_string()))?;
                Node::Repeat(Box::new(previous), 1, None)
            }
            '{' => {
                let close = chars[*at..]
                    .iter()
                    .position(|ch| *ch == '}')
                    .ok_or_else(|| PatternError("{ without }".to_string()))?;
                let body: String = chars[*at..*at + close].iter().collect();
                *at += close + 1;
                let (min, max) = match body.split_once(',') {
                    None => {
                        let n = body
                            .trim()
                            .parse()
                            .map_err(|_| PatternError(body.clone()))?;
                        (n, Some(n))
                    }
                    Some((min, max)) => (
                        min.trim().parse().map_err(|_| PatternError(body.clone()))?,
                        if max.trim().is_empty() {
                            None
                        } else {
                            Some(max.trim().parse().map_err(|_| PatternError(body.clone()))?)
                        },
                    ),
                };
                let previous = nodes
                    .pop()
                    .ok_or_else(|| PatternError("{} with nothing before it".to_string()))?;
                Node::Repeat(Box::new(previous), min, max)
            }
            ch => Node::Char(ch),
        };
        nodes.push(node);
    }
    if in_group {
        return Err(PatternError("unbalanced (".to_string()));
    }
    Ok(nodes)
}

/// `[…]` after its `[`.
fn set(chars: &[char], at: &mut usize) -> Result<Node, PatternError> {
    let negated = chars.get(*at) == Some(&'!');
    if negated {
        *at += 1;
    }
    let mut ranges = Vec::new();
    loop {
        let Some(&ch) = chars.get(*at) else {
            return Err(PatternError("[ without ]".to_string()));
        };
        *at += 1;
        if ch == ']' && !ranges.is_empty() {
            break;
        }
        let ch = if ch == '\\' {
            let escaped = *chars
                .get(*at)
                .ok_or_else(|| PatternError("\\ at the end".to_string()))?;
            *at += 1;
            escaped
        } else {
            ch
        };
        if chars.get(*at) == Some(&'-') && chars.get(*at + 1).is_some_and(|next| *next != ']') {
            let to = chars[*at + 1];
            *at += 2;
            if to < ch {
                return Err(PatternError(format!("{ch}-{to} goes backwards")));
            }
            ranges.push((ch, to));
        } else {
            ranges.push((ch, ch));
        }
    }
    Ok(Node::Set(ranges, negated))
}

// ---- matching ----------------------------------------------------------------

/// How two characters compare under the options.
#[derive(Clone, Copy)]
struct Fold {
    case: bool,
    width: bool,
    kana: bool,
}

impl Fold {
    fn of(options: &SearchOptions) -> Fold {
        if options.wildcards {
            // Word's wildcard search is exact.
            return Fold {
                case: true,
                width: true,
                kana: true,
            };
        }
        Fold {
            case: options.match_case,
            width: options.match_width,
            kana: options.match_kana,
        }
    }

    fn normal(self, ch: char) -> char {
        let mut ch = ch;
        if !self.width {
            ch = narrow(ch);
        }
        if !self.kana {
            ch = to_hiragana(ch);
        }
        // Nothing from the CJK radicals to Yi has a case; the lookup is slow.
        if !self.case && !matches!(ch, '\u{2E80}'..='\u{A63F}') {
            ch = ch.to_lowercase().next().unwrap_or(ch);
        }
        ch
    }

    fn same(self, a: char, b: char) -> bool {
        a == b || self.normal(a) == self.normal(b)
    }
}

/// A full-width letter, digit or sign as its half-width one, and a
/// half-width katakana as its full-width one.
pub fn narrow(ch: char) -> char {
    let code = ch as u32;
    match code {
        0xFF01..=0xFF5E => char::from_u32(code - 0xFEE0).unwrap_or(ch),
        0x3000 => ' ',
        0xFF66..=0xFF9D => {
            const KANA: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";
            KANA.chars().nth((code - 0xFF66) as usize).unwrap_or(ch)
        }
        _ => ch,
    }
}

/// A katakana as the hiragana of the same sound.
pub fn to_hiragana(ch: char) -> char {
    let code = ch as u32;
    match code {
        0x30A1..=0x30F6 => char::from_u32(code - 0x60).unwrap_or(ch),
        _ => ch,
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

type Captures = Vec<Option<(usize, usize)>>;

struct Matcher<'a> {
    text: &'a [char],
    fold: Fold,
}

impl Matcher<'_> {
    fn at_word_start(&self, pos: usize) -> bool {
        pos < self.text.len()
            && is_word_char(self.text[pos])
            && (pos == 0 || !is_word_char(self.text[pos - 1]))
    }

    fn at_word_end(&self, pos: usize) -> bool {
        pos > 0
            && is_word_char(self.text[pos - 1])
            && (pos == self.text.len() || !is_word_char(self.text[pos]))
    }

    /// One character against a single-character node.
    fn one(&self, node: &Node, ch: char) -> bool {
        match node {
            Node::Char(want) => self.fold.same(*want, ch),
            Node::Any => ch != '\r',
            Node::Class(Class::Digit) => ch.is_numeric(),
            Node::Class(Class::Letter) => ch.is_alphabetic(),
            Node::Class(Class::White) => matches!(ch, ' ' | '\t' | '\u{3000}' | '\u{00A0}'),
            Node::Set(ranges, negated) => {
                let inside = ranges.iter().any(|(from, to)| *from <= ch && ch <= *to);
                inside != *negated
            }
            _ => false,
        }
    }

    /// Matches `nodes` from `pos`, then whatever `then` asks of the rest.
    fn seq(
        &self,
        nodes: &[Node],
        pos: usize,
        caps: &mut Captures,
        then: &mut dyn FnMut(usize, &mut Captures) -> bool,
    ) -> bool {
        let Some((first, rest)) = nodes.split_first() else {
            return then(pos, caps);
        };
        match first {
            Node::WordStart => self.at_word_start(pos) && self.seq(rest, pos, caps, then),
            Node::WordEnd => self.at_word_end(pos) && self.seq(rest, pos, caps, then),
            Node::Group(index, inner) => {
                let index = *index;
                let start = pos;
                self.seq(inner, pos, caps, &mut |end, caps: &mut Captures| {
                    let saved = caps[index];
                    caps[index] = Some((start, end));
                    if self.seq(rest, end, caps, then) {
                        return true;
                    }
                    caps[index] = saved;
                    false
                })
            }
            Node::Lazy => {
                let mut end = pos;
                loop {
                    if self.seq(rest, end, caps, then) {
                        return true;
                    }
                    if end >= self.text.len() {
                        return false;
                    }
                    end += 1;
                }
            }
            Node::Repeat(inner, min, max) => {
                self.repeat(inner, *min, *max, 0, pos, rest, caps, then)
            }
            single => {
                pos < self.text.len()
                    && self.one(single, self.text[pos])
                    && self.seq(rest, pos + 1, caps, then)
            }
        }
    }

    /// `inner` repeated, as many times as will do (greedy), then the rest.
    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        inner: &Node,
        min: usize,
        max: Option<usize>,
        count: usize,
        pos: usize,
        rest: &[Node],
        caps: &mut Captures,
        then: &mut dyn FnMut(usize, &mut Captures) -> bool,
    ) -> bool {
        if max.is_none_or(|max| count < max) {
            let once = std::slice::from_ref(inner);
            let tried = self.seq(once, pos, caps, &mut |next, caps: &mut Captures| {
                next > pos && self.repeat(inner, min, max, count + 1, next, rest, caps, then)
            });
            if tried {
                return true;
            }
        }
        count >= min && self.seq(rest, pos, caps, then)
    }
}

/// A compiled query.
pub struct Pattern {
    nodes: Vec<Node>,
    groups: usize,
}

impl Pattern {
    pub fn compile(query: &str, options: &SearchOptions) -> Result<Pattern, PatternError> {
        let (mut nodes, groups) = if options.wildcards {
            compile_wildcards(query)?
        } else {
            (compile_plain(query)?, 0)
        };
        if options.ignore_punctuation || options.ignore_whitespace {
            nodes.retain(|node| match node {
                Node::Char(ch) => !skipped(*ch, options),
                _ => true,
            });
        }
        Ok(Pattern { nodes, groups })
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The character every match starts with, as the query has it.
    fn first_char(&self) -> Option<char> {
        match self.nodes.first() {
            Some(Node::Char(first)) => Some(*first),
            _ => None,
        }
    }

    /// Whether every match lies in one paragraph: characters alone, none of
    /// them a paragraph mark.
    fn stays_in_a_paragraph(&self) -> bool {
        let text = |node: &Node| matches!(node, Node::Char(ch) if *ch != '\r');
        self.nodes.iter().all(text)
    }
}

/// Whether 句読点を無視する or 空白文字を無視する leaves `ch` out of both
/// the text and the query.
fn skipped(ch: char, options: &SearchOptions) -> bool {
    (options.ignore_whitespace && matches!(ch, ' ' | '\t' | '\u{3000}' | '\u{00A0}'))
        || (options.ignore_punctuation
            && !matches!(ch, '\r' | '\n')
            && (ch.is_ascii_punctuation()
                || matches!(
                    ch,
                    '、' | '。'
                        | '，'
                        | '．'
                        | '・'
                        | '：'
                        | '；'
                        | '？'
                        | '！'
                        | '「'
                        | '」'
                        | '『'
                        | '』'
                        | '（'
                        | '）'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '…'
                        | '—'
                        | '–'
                )))
}

/// A match in a flat text: its character range and its groups'.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMatch {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<Option<(usize, usize)>>,
}

/// Every match of `pattern` in `text`, left to right, none overlapping.
pub fn find_in(text: &[char], pattern: &Pattern, options: &SearchOptions) -> Vec<TextMatch> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let matcher = Matcher {
        text,
        fold: Fold::of(options),
    };
    let first = pattern.first_char().map(|ch| (ch, matcher.fold.normal(ch)));
    let mut found = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let here = text[pos];
        if first.is_some_and(|(ch, normal)| here != ch && matcher.fold.normal(here) != normal) {
            pos += 1;
            continue;
        }
        let mut caps: Captures = vec![None; pattern.groups + 1];
        let mut end = None;
        let mut groups = Vec::new();
        matcher.seq(
            &pattern.nodes,
            pos,
            &mut caps,
            &mut |at, caps: &mut Captures| {
                if at == pos {
                    return false;
                }
                end = Some(at);
                groups = caps.clone();
                true
            },
        );
        match end {
            Some(end) if edges_ok(&matcher, pos, end, options) => {
                found.push(TextMatch {
                    start: pos,
                    end,
                    groups,
                });
                pos = end;
            }
            _ => pos += 1,
        }
    }
    found
}

fn edges_ok(matcher: &Matcher<'_>, start: usize, end: usize, options: &SearchOptions) -> bool {
    if options.wildcards {
        return true;
    }
    let text = matcher.text;
    let before = |pos: usize| pos > 0 && is_word_char(text[pos - 1]);
    let after = |pos: usize| pos < text.len() && is_word_char(text[pos]);
    let starts_word = !(is_word_char(text[start]) && before(start));
    let ends_word = !(is_word_char(text[end - 1]) && after(end));
    (!options.whole_word || (starts_word && ends_word))
        && (!options.match_prefix || starts_word)
        && (!options.match_suffix || ends_word)
}

/// What replaces a match: the template with `\1`…`\9` (wildcards), `^&`
/// and the `^` codes filled in.
pub fn expand_replacement(
    template: &str,
    found: &[char],
    groups: &[Option<(usize, usize)>],
    text: &[char],
    wildcards: bool,
) -> String {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        at += 1;
        match ch {
            '\\' if wildcards => match chars.get(at) {
                Some(digit) if digit.is_ascii_digit() => {
                    let index = digit.to_digit(10).unwrap_or(0) as usize;
                    at += 1;
                    if let Some(Some((start, end))) = groups.get(index) {
                        out.extend(&text[*start..*end]);
                    }
                }
                Some(other) => {
                    out.push(*other);
                    at += 1;
                }
                None => out.push('\\'),
            },
            '^' => match chars.get(at) {
                Some('&') => {
                    out.extend(found);
                    at += 1;
                }
                Some(digit) if digit.is_ascii_digit() => {
                    if let Some(ch) = numbered_char(&chars, &mut at) {
                        out.push(ch);
                    }
                }
                Some(code) => {
                    at += 1;
                    match special_char(*code) {
                        Some(ch) => out.push(ch),
                        None => {
                            out.push('^');
                            out.push(*code);
                        }
                    }
                }
                None => out.push('^'),
            },
            ch => out.push(ch),
        }
    }
    out
}

// ---- the document as one text --------------------------------------------------

/// The paragraphs a search reads, as one text: each character's place in
/// the document, and a `\r` for each paragraph's mark.
pub struct FlatText {
    pub chars: Vec<char>,
    /// Where each character is, in document offsets; one more entry, for the
    /// end.
    pub places: Vec<Position>,
    /// Where each character ends.
    ends: Vec<Position>,
}

impl FlatText {
    /// The paragraphs `paragraphs` of `document`, each as `text_of` gives it,
    /// leaving out what the options skip and what lies outside `within`.
    pub fn build<T: Into<ShownText>>(
        paragraphs: &[usize],
        text_of: impl Fn(usize) -> T,
        options: &SearchOptions,
        within: Option<(Position, Position)>,
    ) -> FlatText {
        Self::build_joined(paragraphs, text_of, |_| false, options, within)
    }

    /// [`Self::build`] where a paragraph whose mark is hidden reads on into
    /// the next.
    fn build_joined<T: Into<ShownText>>(
        paragraphs: &[usize],
        text_of: impl Fn(usize) -> T,
        mark_hidden: impl Fn(usize) -> bool,
        options: &SearchOptions,
        within: Option<(Position, Position)>,
    ) -> FlatText {
        let mut chars = Vec::new();
        let mut places = Vec::new();
        let mut ends = Vec::new();
        let inside =
            |place: Position| within.is_none_or(|(start, end)| place >= start && place < end);
        for &index in paragraphs {
            let shown: ShownText = text_of(index).into();
            let text = shown.as_str();
            for (at, ch) in text.char_indices() {
                let range = shown.document_range(at..at + ch.len_utf8());
                if skipped(ch, options) || !inside((index, range.start)) {
                    continue;
                }
                chars.push(ch);
                places.push((index, range.start));
                ends.push((index, range.end));
            }
            let end = shown.document_range(text.len()..text.len()).end;
            if inside((index, end)) && !mark_hidden(index) {
                chars.push('\r');
                places.push((index, end));
                ends.push((index + 1, 0));
            }
        }
        let end = places
            .last()
            .map(|(paragraph, offset)| (*paragraph + 1, 0).max((*paragraph, *offset)))
            .unwrap_or((0, 0));
        places.push(end);
        FlatText {
            chars,
            places,
            ends,
        }
    }

    /// The document position after flat character `index - 1`: the end of
    /// a range that ends there.
    pub fn end_place(&self, index: usize) -> Position {
        match index.checked_sub(1) {
            Some(last) => self.ends[last],
            None => self.places[0],
        }
    }

    /// Where the note marks and objects among the characters `range` are.
    fn objects(&self, range: Range<usize>) -> Vec<(Position, Position)> {
        range
            .filter(|&at| [NOTE_MARK, OBJECT].contains(&self.chars[at]))
            .map(|at| (self.places[at], self.ends[at]))
            .collect()
    }
}

/// A match in the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub start: Position,
    pub end: Position,
    /// What was found, for the replacement.
    pub found: String,
    /// The characters of `found` each group matched.
    pub groups: Vec<Option<(usize, usize)>>,
    /// Where the note marks and objects `found` has stand-ins for are, in
    /// order. No text holds them: a replacement leaves them in place.
    pub objects: Vec<(Position, Position)>,
    /// Where the paragraph mark is that `found` ends with.
    pub last_mark: Option<Position>,
}

impl SearchHit {
    fn move_paragraphs(&mut self, moved: impl Fn(usize) -> usize) {
        let places = [&mut self.start, &mut self.end].into_iter();
        let objects = (self.objects.iter_mut()).flat_map(|(start, end)| [start, end]);
        for place in places.chain(objects).chain(&mut self.last_mark) {
            place.0 = moved(place.0);
        }
    }
}

/// The paragraphs of a document a scope searches.
pub fn scope_paragraphs(document: &WordDocument, scope: Scope) -> Vec<usize> {
    (0..document.paragraph_count())
        .filter(|&index| match scope {
            Scope::Main | Scope::Selection => {
                document.is_body_paragraph_surface(index)
                    || document.is_text_box_paragraph_surface(index)
            }
            Scope::Notes => document.is_note_paragraph_surface(index),
        })
        .collect()
}

/// `paragraphs` in the runs that join when their marks are deleted: a match
/// goes on from one paragraph to the next within a cell, a text box, a note or
/// the body between two tables, and not out of it.
fn joined_runs(document: &WordDocument, paragraphs: &[usize]) -> Vec<Vec<usize>> {
    let mut left: BTreeSet<usize> = paragraphs.iter().copied().collect();
    let mut runs = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut run = vec![first];
        let mut last = first;
        while let Some(next) = document.joined_paragraph(last) {
            if !left.remove(&next) {
                break;
            }
            run.push(next);
            last = next;
        }
        runs.push(run);
    }
    runs
}

/// The run properties of the character at document `offset` of a paragraph.
fn run_at(document: &WordDocument, index: usize, offset: usize) -> Option<RunProperties> {
    let paragraph = document.paragraph(index)?;
    for (run, range) in paragraph
        .runs
        .iter()
        .zip(document.rendered_run_ranges(index))
    {
        if range.contains(&offset) {
            return run.properties.clone();
        }
    }
    paragraph.runs.last().and_then(|run| run.properties.clone())
}

fn paragraph_style(document: &WordDocument, index: usize) -> Option<String> {
    document
        .paragraph(index)?
        .properties
        .as_ref()?
        .style
        .as_deref()
        .map(str::to_string)
}

/// 検索と置換 with every option, for every session.
pub trait WordSearch: WordSession {
    /// Every match, in reading order.
    fn search(&self, query: &str, options: &SearchOptions) -> Result<Vec<SearchHit>, PatternError> {
        let document = self.word_document();
        let within = match options.scope {
            Scope::Selection => self.selection_range().and_then(|range| {
                let (start, end) = range.normalized();
                (start != end)
                    .then_some(((start.paragraph, start.offset), (end.paragraph, end.offset)))
            }),
            _ => None,
        };
        let paragraphs = scope_paragraphs(document, options.scope);
        // 書式 alone: the runs that have it.
        if query.is_empty() {
            if options.format.is_empty() {
                return Ok(Vec::new());
            }
            return Ok(format_runs(self, &paragraphs, &options.format, within));
        }
        let pattern = Pattern::compile(query, options)?;
        let first = (pattern.first_char()).filter(|_| pattern.stays_in_a_paragraph());
        let fold = Fold::of(options);
        let normal = first.map(|first| fold.normal(first));
        let mut hits = Vec::new();
        for mut paragraphs in joined_runs(document, &paragraphs) {
            if let (Some(first), Some(normal)) = (first, normal) {
                // Paragraphs joined by hidden marks read as one: a match can
                // run on into the next, and a word begin in the one before.
                paragraphs = paragraphs
                    .chunk_by(|&index, _| self.paragraph_mark_hidden(index))
                    .filter(|joined| {
                        joined.iter().any(|&index| {
                            let shown = self.shown_text(index);
                            let text = shown.as_str();
                            text.contains(first) || text.chars().any(|ch| fold.normal(ch) == normal)
                        })
                    })
                    .flatten()
                    .copied()
                    .collect();
            }
            if !paragraphs.is_empty() {
                hits.extend(self.search_run(&paragraphs, &pattern, options, within));
            }
        }
        hits.sort_by_key(|hit| hit.start);
        Ok(hits)
    }

    /// The matches in `paragraphs`, which join into one.
    fn search_run(
        &self,
        paragraphs: &[usize],
        pattern: &Pattern,
        options: &SearchOptions,
        within: Option<(Position, Position)>,
    ) -> Vec<SearchHit> {
        let document = self.word_document();
        let flat = FlatText::build_joined(
            paragraphs,
            |index| self.shown_text(index),
            // What ends a cell is no paragraph mark to Word's search.
            |index| self.paragraph_mark_hidden(index) || document.ends_a_cell(index),
            options,
            within,
        );
        find_in(&flat.chars, pattern, options)
            .into_iter()
            .map(|found| SearchHit {
                start: flat.places[found.start],
                end: flat.end_place(found.end),
                found: flat.chars[found.start..found.end].iter().collect(),
                groups: found
                    .groups
                    .iter()
                    .map(|group| group.map(|(from, to)| (from - found.start, to - found.start)))
                    .collect(),
                objects: flat.objects(found.start..found.end),
                last_mark: (flat.chars[found.end - 1] == '\r').then(|| flat.places[found.end - 1]),
            })
            // The document's last paragraph mark cannot go: a match that
            // takes it stops before it.
            .filter_map(|mut hit| {
                let count = document.paragraph_count();
                if hit.end.0 >= count && count > 0 {
                    let last = count - 1;
                    hit.end = (last, document.rendered_paragraph_len(last));
                    if hit.found.ends_with('\r') {
                        hit.found.pop();
                        hit.last_mark = None;
                        let length = hit.found.chars().count();
                        for (from, to) in hit.groups.iter_mut().flatten() {
                            *from = (*from).min(length);
                            *to = (*to).min(length);
                        }
                    }
                }
                (hit.start < hit.end).then_some(hit)
            })
            .filter(|hit| {
                options.format.is_empty() || {
                    let style = paragraph_style(document, hit.start.0);
                    hit_chars(&flat, hit).all(|(paragraph, offset)| {
                        options.format.matches(
                            run_at(document, paragraph, offset).as_ref(),
                            if paragraph == hit.start.0 {
                                style.as_deref()
                            } else {
                                None
                            },
                        )
                    })
                }
            })
            .collect()
    }

    /// The match 次を検索 goes to from `from` (the caret, or the end of the
    /// match shown), the way the options' direction says; `None` when there
    /// is none that way.
    fn search_next(
        &self,
        query: &str,
        options: &SearchOptions,
        from: Position,
        current: Option<&SearchHit>,
    ) -> Result<Option<SearchHit>, PatternError> {
        let hits = self.search(query, options)?;
        let after = current.map(|hit| hit.start).unwrap_or(from);
        Ok(match options.direction {
            Direction::Down => hits.into_iter().find(|hit| {
                hit.start >= from && current.is_none_or(|current| hit.start > current.start)
            }),
            Direction::Up => hits.into_iter().rev().find(|hit| hit.start < after),
            Direction::All => {
                let next = hits
                    .iter()
                    .find(|hit| hit.start > after || (current.is_none() && hit.start >= after))
                    .cloned();
                next.or_else(|| hits.first().cloned())
            }
        })
    }

    /// Replaces one match with the template, its `\1` and `^` codes filled
    /// in and the replacement's formatting put on; returns where it ends.
    fn replace_hit(
        &mut self,
        hit: &SearchHit,
        template: &str,
        options: &SearchOptions,
    ) -> Result<Position, String> {
        let (commands, end) = replace_commands(self.word_document(), hit, template, options)?;
        let end = ReplacementEnd::of(self.word_document(), end);
        if !commands.is_empty() {
            self.apply_commands(commands, false)?;
        }
        let at = end.place(self.word_document());
        let format = format_commands(self.word_document(), hit, template, options, at);
        if !format.is_empty() {
            self.apply_commands(format, false)?;
        }
        self.set_selection_range(Some(SelectionRange::collapsed(TextPosition::new(
            at.0, at.1,
        ))));
        Ok(at)
    }

    /// すべて置換: every match, last first, as one undo step. Answers how
    /// many.
    fn replace_every(
        &mut self,
        query: &str,
        template: &str,
        options: &SearchOptions,
    ) -> Result<usize, String> {
        let hits = self.search(query, options).map_err(|error| error.0)?;
        let count = hits.len();
        // A match in the body can have text boxes between its paragraphs: what
        // is added there moves the paragraphs behind, and not the other way.
        let (boxed, mut others): (Vec<_>, Vec<_>) = (hits.into_iter())
            .partition(|hit| (self.word_document()).is_text_box_paragraph_surface(hit.start.0));
        let unboxed = |document: &WordDocument| -> Vec<usize> {
            (0..document.paragraph_count())
                .filter(|&index| !document.is_text_box_paragraph_surface(index))
                .collect()
        };
        if !boxed.is_empty() && !others.is_empty() {
            let before = unboxed(self.word_document());
            self.replace_hits(&boxed, template, options)?;
            let after = unboxed(self.word_document());
            for hit in &mut others {
                hit.move_paragraphs(|index| {
                    (before.binary_search(&index).ok())
                        .and_then(|at| after.get(at).copied())
                        .unwrap_or(index)
                });
            }
        } else {
            others.extend(boxed);
        }
        self.replace_hits(&others, template, options)?;
        Ok(count)
    }

    /// Replaces `hits`, none of which is inside another, last first.
    fn replace_hits(
        &mut self,
        hits: &[SearchHit],
        template: &str,
        options: &SearchOptions,
    ) -> Result<(), String> {
        if formats_replacement(template, options) {
            for hit in hits.iter().rev() {
                self.replace_hit(hit, template, options)?;
            }
            return Ok(());
        }
        let mut commands = Vec::new();
        for hit in hits.iter().rev() {
            commands.extend(replace_commands(self.word_document(), hit, template, options)?.0);
        }
        if !commands.is_empty() {
            self.apply_final_commands(commands)?;
        }
        Ok(())
    }

    /// How many matches [`Self::replace_every`] replaces, and the commands it
    /// does it with, when those of one go by the document as it is.
    fn replace_every_commands(
        &self,
        query: &str,
        template: &str,
        options: &SearchOptions,
    ) -> Result<Option<(usize, Vec<HeadlessCommand>)>, String> {
        if formats_replacement(template, options) {
            return Ok(None);
        }
        let document = self.word_document();
        let hits = self.search(query, options).map_err(|error| error.0)?;
        let boxed = (hits.iter())
            .filter(|hit| document.is_text_box_paragraph_surface(hit.start.0))
            .count();
        if boxed > 0 && boxed < hits.len() {
            return Ok(None);
        }
        let mut commands = Vec::new();
        for hit in hits.iter().rev() {
            commands.extend(replace_commands(document, hit, template, options)?.0);
        }
        Ok(Some((hits.len(), commands)))
    }
}

impl<T: WordSession + ?Sized> WordSearch for T {}

/// The document positions of a hit's characters.
fn hit_chars<'a>(flat: &'a FlatText, hit: &'a SearchHit) -> impl Iterator<Item = Position> + 'a {
    flat.places
        .iter()
        .zip(flat.chars.iter())
        .filter(move |(place, ch)| **place >= hit.start && **place < hit.end && **ch != '\r')
        .map(|(place, _)| *place)
}

/// The runs of `paragraphs` with formatting `format`, as hits.
fn format_runs<S: WordSession + ?Sized>(
    session: &S,
    paragraphs: &[usize],
    format: &FormatFilter,
    within: Option<(Position, Position)>,
) -> Vec<SearchHit> {
    let document = session.word_document();
    let mut hits = Vec::new();
    for &index in paragraphs {
        let Some(paragraph) = document.paragraph(index) else {
            continue;
        };
        let style = paragraph_style(document, index);
        let hidden = session.hidden_text(index);
        let mut open: Option<usize> = None;
        let mut open_end = 0;
        let close = |open: &mut Option<usize>, end: usize, hits: &mut Vec<SearchHit>| {
            if let Some(start) = open.take() {
                let (start, end) = ((index, start), (index, end));
                let flat = FlatText::build(
                    &[index],
                    |index| session.shown_text(index),
                    &SearchOptions::default(),
                    Some((start, end)),
                );
                if !flat.chars.is_empty() {
                    hits.push(SearchHit {
                        start,
                        end,
                        found: flat.chars.iter().collect(),
                        groups: Vec::new(),
                        objects: flat.objects(0..flat.chars.len()),
                        last_mark: None,
                    });
                }
            }
        };
        for (run, range) in paragraph
            .runs
            .iter()
            .zip(document.rendered_run_ranges(index))
        {
            // A hit runs on across what the view hides.
            if hidden
                .iter()
                .any(|gap| gap.start <= range.start && range.end <= gap.end)
            {
                continue;
            }
            let (at, end) = (range.start, range.end);
            let inside = within.is_none_or(|(from, to)| (index, at) >= from && (index, end) <= to);
            if inside
                && !run.text.is_empty()
                && format.matches(run.properties.as_ref(), style.as_deref())
            {
                open.get_or_insert(at);
                open_end = end;
            } else {
                close(&mut open, open_end, &mut hits);
            }
        }
        close(&mut open, open_end, &mut hits);
    }
    hits
}

/// Stands for the `n`th object of a match while its replacement is filled in.
fn object_char(n: usize) -> char {
    u32::try_from(n)
        .ok()
        .and_then(|n| char::from_u32(0x10_0000 + n))
        .unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// Whether the text that replaces a match is formatted. Where it is shows
/// only once it is in: text the view hides can stay in the match.
fn formats_replacement(template: &str, options: &SearchOptions) -> bool {
    !template.is_empty() && !options.replace_format.is_empty()
}

/// The commands that format what replaced `hit` and ends at `end`, and not the
/// notes and text boxes of the paragraphs it is in.
fn format_commands(
    document: &WordDocument,
    hit: &SearchHit,
    template: &str,
    options: &SearchOptions,
    end: Position,
) -> Vec<HeadlessCommand> {
    if !formats_replacement(template, options) {
        return Vec::new();
    }
    let paragraph_style = hit.start.0 != end.0 || (hit.start.1 == 0 && hit.found.ends_with('\r'));
    let story = ReplacementEnd::story_of(document, hit.start.0);
    // Nothing of a paragraph that it ends in front of is its own.
    let last = end.0 - usize::from(end.1 == 0 && end.0 > hit.start.0);
    let paragraphs: Vec<usize> = (hit.start.0..=last)
        .filter(|&index| ReplacementEnd::story_of(document, index) == story)
        .collect();
    (paragraphs.chunk_by(|left, right| left + 1 == *right))
        .flat_map(|paragraphs| {
            let (first, last) = (paragraphs[0], paragraphs[paragraphs.len() - 1]);
            let from = if first == hit.start.0 { hit.start.1 } else { 0 };
            let to = if last == end.0 {
                end.1
            } else {
                document.rendered_paragraph_len(last)
            };
            if (first, from) < (last, to) {
                return (options.replace_format).commands(
                    (first, from),
                    (last, to),
                    paragraph_style,
                );
            }
            // Of an empty paragraph only the style.
            let style = (options.replace_format.style.clone()).filter(|_| paragraph_style);
            FormatFilter {
                style,
                ..FormatFilter::default()
            }
            .commands((first, from), (last, to), true)
        })
        .collect()
}

/// Where a replacement ends, by what is behind it, which it leaves alone.
struct ReplacementEnd {
    /// Whether the paragraph is a note's, and a text box's.
    story: (bool, bool),
    /// How many paragraphs of such a story are behind it.
    paragraphs: usize,
    /// How much of the paragraph is behind it.
    text: usize,
}

impl ReplacementEnd {
    fn story_of(document: &WordDocument, index: usize) -> (bool, bool) {
        (
            document.is_note_paragraph_surface(index),
            document.is_text_box_paragraph_surface(index),
        )
    }

    fn of(document: &WordDocument, end: Position) -> Self {
        let story = Self::story_of(document, end.0);
        let behind = end.0 + 1..document.paragraph_count();
        Self {
            story,
            paragraphs: behind
                .filter(|&index| Self::story_of(document, index) == story)
                .count(),
            text: (document.rendered_paragraph_len(end.0)).saturating_sub(end.1),
        }
    }

    fn place(&self, document: &WordDocument) -> Position {
        let index = (0..document.paragraph_count())
            .rev()
            .filter(|&index| Self::story_of(document, index) == self.story)
            .nth(self.paragraphs)
            .unwrap_or(0);
        let length = document.rendered_paragraph_len(index);
        (index, length.saturating_sub(self.text))
    }
}

/// The commands that replace `hit`, each at a place the ones before it leave
/// as it was, and where the text begins that the replacement is in front of.
fn replace_commands(
    document: &WordDocument,
    hit: &SearchHit,
    template: &str,
    options: &SearchOptions,
) -> Result<(Vec<HeadlessCommand>, Position), String> {
    // 書式 alone: the text stays as it is.
    if template.is_empty() && !options.replace_format.is_empty() {
        let commands =
            (options.replace_format).commands(hit.start, hit.end, hit.found.contains('\r'));
        return Ok((commands, hit.end));
    }
    let mut objects = 0;
    let found: Vec<char> = hit
        .found
        .chars()
        .map(|ch| {
            if [NOTE_MARK, OBJECT].contains(&ch) {
                objects += 1;
                object_char(objects - 1)
            } else {
                ch
            }
        })
        .collect();
    let replacement = expand_replacement(template, &found, &hit.groups, &found, options.wildcards);
    // The text between the objects that stay. Each stays once and in its
    // place; one the replacement leaves out goes with the text around it.
    // One that it has behind a later one would have to move.
    let mut pieces = vec![(hit.start, hit.end, String::new())];
    let mut kept: Vec<usize> = Vec::new();
    for ch in replacement.chars() {
        match (0..hit.objects.len()).find(|&n| ch == object_char(n)) {
            Some(n) if kept.last().is_none_or(|&last| n > last) => {
                let (start, end) = hit.objects[n];
                if let Some(before) = pieces.last_mut() {
                    before.1 = start;
                }
                pieces.push((end, hit.end, String::new()));
                kept.push(n);
            }
            Some(n) if kept.contains(&n) => {}
            Some(_) => {
                return Err("the replacement puts notes or objects in another order".into());
            }
            // What XML cannot hold would make the document impossible to save.
            None if ch < ' ' && !['\t', '\n', '\r', '\u{c}', '\u{e}'].contains(&ch) => {}
            None => {
                if let Some((_, _, text)) = pieces.last_mut() {
                    text.push(ch);
                }
            }
        }
    }
    let mut commands = Vec::new();
    let mut behind = hit.end;
    if let (Some(mark), Some((_, end, text))) = (hit.last_mark, pieces.last_mut()) {
        let next = document.joined_paragraph(mark.0);
        behind = next.map_or(mark, |next| (next, 0));
        // The mark goes where the next paragraph can be joined: not at the end
        // of the document or a text box, or in front of a table or its notes.
        *end = if next == Some(mark.0 + 1) {
            behind
        } else {
            mark
        };
        // The last mark of the replacement is the one that is there: the text
        // after it is the next paragraph's. Where there is none to go on in,
        // all of it goes in front.
        if let Some((lines, last)) = text.rsplit_once('\r') {
            *end = mark;
            if next.is_some() || last.is_empty() {
                if !last.is_empty() {
                    commands.push(HeadlessCommand::InsertText {
                        paragraph: behind.0,
                        offset: 0,
                        text: last.to_string(),
                    });
                }
                *text = lines.to_string();
            }
        } else if *end == mark && next.is_some() {
            behind = mark;
        }
    }
    for (start, end, text) in pieces.iter().rev() {
        let mut lines = text.split('\r');
        let first = lines.next().unwrap_or_default();
        // The lines behind the first go in at the end, last first: text that
        // the view hides can stay in the range, so what is put in its place
        // does not say where it ends.
        for line in lines.rev() {
            if !line.is_empty() {
                commands.push(HeadlessCommand::InsertText {
                    paragraph: end.0,
                    offset: end.1,
                    text: line.to_string(),
                });
            }
            commands.push(HeadlessCommand::InsertParagraphBreak {
                paragraph: end.0,
                offset: end.1,
                count: 1,
            });
        }
        if start < end {
            commands.push(HeadlessCommand::ReplaceRange {
                start_paragraph: start.0,
                start_offset: start.1,
                end_paragraph: end.0,
                end_offset: end.1,
                text: first.to_string(),
            });
        } else if !first.is_empty() {
            commands.push(HeadlessCommand::InsertText {
                paragraph: start.0,
                offset: start.1,
                text: first.to_string(),
            });
        }
    }
    Ok((commands, behind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, query: &str, options: &SearchOptions) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let pattern = Pattern::compile(query, options).unwrap();
        find_in(&chars, &pattern, options)
            .into_iter()
            .map(|hit| chars[hit.start..hit.end].iter().collect())
            .collect()
    }

    fn wild() -> SearchOptions {
        SearchOptions {
            wildcards: true,
            ..SearchOptions::default()
        }
    }

    #[test]
    fn word_wildcards() {
        let w = wild();
        assert_eq!(find("cat cot cut", "c?t", &w), ["cat", "cot", "cut"]);
        assert_eq!(find("sad and sed", "s*d", &w), ["sad", "sed"]);
        assert_eq!(find("b1 c2 d3", "[b-c][0-9]", &w), ["b1", "c2"]);
        assert_eq!(find("bat cat rat", "[!bc]at", &w), ["rat"]);
        assert_eq!(find("10 100 1000", "10{2}", &w), ["100", "100"]);
        assert_eq!(find("1 10 100 1000", "<10{1,2}>", &w), ["10", "100"]);
        assert_eq!(find("lot loot looot", "lo@t", &w), ["lot", "loot", "looot"]);
        assert_eq!(find("interesting test", "<te*>", &w), ["test"]);
        assert_eq!(find("a.b a-b", "a\\.b", &w), ["a.b"]);
        // Exact: wildcards always match case.
        assert_eq!(find("Cat cat", "cat", &w), ["cat"]);
        assert!(Pattern::compile("(ab", &w).is_err());
        assert!(Pattern::compile("[z-a]", &w).is_err());
    }

    #[test]
    fn groups_fill_the_replacement() {
        let w = wild();
        let text: Vec<char> = "Smith John".chars().collect();
        let pattern = Pattern::compile("(<*>) (<*>)", &w).unwrap();
        let hit = &find_in(&text, &pattern, &w)[0];
        let out = expand_replacement(
            "\\2 \\1",
            &text[hit.start..hit.end],
            &hit.groups,
            &text,
            true,
        );
        assert_eq!(out, "John Smith");
        assert_eq!(
            expand_replacement("[^&]^p", &['x'], &[None], &[], false),
            "[x]\r"
        );
        assert_eq!(
            expand_replacement("^t^^^l^0169", &[], &[None], &[], false),
            "\t^\n©"
        );
    }

    #[test]
    fn special_characters() {
        let plain = SearchOptions::default();
        assert_eq!(find("a\tb", "^t", &plain), ["\t"]);
        assert_eq!(find("one\rtwo", "e^pt", &plain), ["e\rt"]);
        assert_eq!(find("a1b22", "^#", &plain), ["1", "2", "2"]);
        assert_eq!(find("1a2", "^$", &plain), ["a"]);
        assert_eq!(find("ab", "a^?", &plain), ["ab"]);
        assert_eq!(find("a  \t b", "a^wb", &plain), ["a  \t b"]);
        assert_eq!(find("x^y", "^^", &plain), ["^"]);
        assert_eq!(find("x\u{000C}y", "^m", &plain), ["\u{000C}"]);
    }

    #[test]
    fn characters_taken_as_caseless_are() {
        for ch in '\u{2E80}'..='\u{A63F}' {
            assert!(ch.to_lowercase().eq([ch]), "{ch:?}");
        }
    }

    #[test]
    fn options_for_words_width_kana_and_skipping() {
        let prefix = SearchOptions {
            match_prefix: true,
            ..SearchOptions::default()
        };
        assert_eq!(
            find("preview review", "view", &prefix),
            Vec::<String>::new()
        );
        assert_eq!(find("viewing preview", "view", &prefix), ["view"]);
        let suffix = SearchOptions {
            match_suffix: true,
            ..SearchOptions::default()
        };
        assert_eq!(find("viewing preview", "view", &suffix), ["view"]);
        // Width and kana fold unless told apart.
        let loose = SearchOptions::default();
        assert_eq!(find("ＡＢＣ abc", "abc", &loose).len(), 2);
        assert_eq!(find("カナ かな", "かな", &loose).len(), 2);
        assert_eq!(find("ｶﾅ", "カナ", &loose).len(), 1);
        let strict = SearchOptions {
            match_width: true,
            match_kana: true,
            match_case: true,
            ..SearchOptions::default()
        };
        assert_eq!(find("ＡＢＣ abc", "abc", &strict), ["abc"]);
        assert_eq!(find("カナ かな", "かな", &strict), ["かな"]);
        // Punctuation and white space left out of both.
        let ignoring = SearchOptions {
            ignore_punctuation: true,
            ignore_whitespace: true,
            ..SearchOptions::default()
        };
        let text: String = "e-mail, e mail"
            .chars()
            .filter(|ch| !skipped(*ch, &ignoring))
            .collect();
        assert_eq!(find(&text, "email", &ignoring).len(), 2);
    }

    #[test]
    fn flat_text_maps_back_to_paragraphs() {
        let texts = ["ab".to_string(), "cd".to_string()];
        let flat = FlatText::build(
            &[0, 1],
            |index| texts[index].clone(),
            &SearchOptions::default(),
            None,
        );
        assert_eq!(flat.chars.iter().collect::<String>(), "ab\rcd\r");
        let pattern = Pattern::compile("b^pc", &SearchOptions::default()).unwrap();
        let hit = &find_in(&flat.chars, &pattern, &SearchOptions::default())[0];
        assert_eq!(flat.places[hit.start], (0, 1));
        assert_eq!(flat.end_place(hit.end), (1, 1));
        // Within a selection.
        let within = FlatText::build(
            &[0, 1],
            |index| texts[index].clone(),
            &SearchOptions::default(),
            Some(((0, 1), (1, 1))),
        );
        assert_eq!(within.chars.iter().collect::<String>(), "b\rc");
    }
}
