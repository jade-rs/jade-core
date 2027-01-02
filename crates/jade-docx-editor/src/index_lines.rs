//! What an index and a table of authorities say: the entries `XE` and `TA`
//! mark, and the lines `INDEX` and `TOA` make of them. It reads the document
//! and no layout, so the renderer-free document crate builds them too.

use std::collections::BTreeMap;

use crate::word_document::{FieldBlockLine, WordDocument};

/// A page as an index or a table of authorities writes it: the physical
/// page (1-based), which orders and merges references, and the label its
/// PAGE field displays there (its section's restart, number format and
/// chapter prefix), which is the text written.
pub type PageAt = (usize, String);
/// A page reference: the physical page it sorts by, its text, and whether
/// it is bold and italic.
pub(crate) type PageRef = (usize, String, bool, bool);
/// A subentry's reading, page references and cross-references (see).
pub(crate) type SubEntry = (Option<String>, Vec<PageRef>, Vec<String>);

/// 索引登録's ページ番号の書式 options other than the number itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryReference {
    /// 現在のページ.
    CurrentPage,
    /// 相互参照: `\t "→ 参照先"`.
    CrossReference(String),
    /// ページ範囲: the pages a bookmark spans (`\r`).
    PageRange(String),
}

/// The 索引登録 dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkEntryDialog {
    pub main: String,
    pub main_reading: String,
    pub sub: String,
    pub sub_reading: String,
    pub reference: EntryReference,
    pub bold: bool,
    pub italic: bool,
}

impl MarkEntryDialog {
    /// Opened on the selected text.
    pub fn for_text(text: &str) -> Self {
        Self {
            main: text.trim().to_string(),
            main_reading: String::new(),
            sub: String::new(),
            sub_reading: String::new(),
            reference: EntryReference::CurrentPage,
            bold: false,
            italic: false,
        }
    }

    /// The `XE` instruction.
    pub fn instruction(&self) -> Result<String, String> {
        let clean = |text: &str| text.replace(['"', '\\', ':'], "").trim().to_string();
        let main = clean(&self.main);
        if main.is_empty() {
            return Err("登録 (メイン) を入力してください".to_string());
        }
        let sub = clean(&self.sub);
        let entry = if sub.is_empty() {
            main
        } else {
            format!("{main}:{sub}")
        };
        let mut instruction = format!("XE \"{entry}\"");
        let main_reading = clean(&self.main_reading);
        let sub_reading = clean(&self.sub_reading);
        if !main_reading.is_empty() || !sub_reading.is_empty() {
            let reading = if sub.is_empty() || sub_reading.is_empty() {
                main_reading
            } else {
                format!("{main_reading}:{sub_reading}")
            };
            instruction.push_str(&format!(" \\y \"{reading}\""));
        }
        match &self.reference {
            EntryReference::CurrentPage => {}
            EntryReference::CrossReference(target) => {
                let target = target.replace(['"', '\\'], "");
                instruction.push_str(&format!(" \\t \"{}\"", target.trim()));
            }
            EntryReference::PageRange(bookmark) => {
                if bookmark.trim().is_empty() {
                    return Err("ブックマークを選んでください".to_string());
                }
                instruction.push_str(&format!(" \\r {}", bookmark.trim()));
            }
        }
        if self.bold {
            instruction.push_str(" \\b");
        }
        if self.italic {
            instruction.push_str(" \\i");
        }
        Ok(instruction)
    }
}

/// A marked index entry, read back from its `XE` field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub main: String,
    pub sub: Option<String>,
    pub main_reading: Option<String>,
    pub sub_reading: Option<String>,
    pub see: Option<String>,
    pub range: Option<String>,
    pub bold: bool,
    pub italic: bool,
    /// `\f`: the kind of index the entry belongs to.
    pub identifier: Option<String>,
    /// The paragraph the field is in.
    pub paragraph: usize,
}

/// Splits a field instruction into words, quoted ones kept whole.
pub(crate) fn words(instruction: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in instruction.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                if !quoted {
                    words.push(std::mem::take(&mut current));
                }
            }
            ch if ch.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            ch => current.push(ch),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// Reads an `XE` instruction.
pub fn parse_entry(instruction: &str, paragraph: usize) -> Option<IndexEntry> {
    let words = words(instruction);
    if !words.first()?.eq_ignore_ascii_case("XE") {
        return None;
    }
    let text = words.get(1)?.clone();
    let mut parts = text.splitn(2, ':');
    let main = parts.next()?.trim().to_string();
    let sub = parts
        .next()
        .map(|sub| sub.trim().to_string())
        .filter(|sub| !sub.is_empty());
    let mut entry = IndexEntry {
        main,
        sub,
        main_reading: None,
        sub_reading: None,
        see: None,
        range: None,
        bold: false,
        italic: false,
        identifier: None,
        paragraph,
    };
    let mut index = 2;
    while index < words.len() {
        match words[index].to_ascii_lowercase().as_str() {
            "\\y" => {
                if let Some(reading) = words.get(index + 1) {
                    let mut parts = reading.splitn(2, ':');
                    entry.main_reading = parts.next().map(str::to_string).filter(|r| !r.is_empty());
                    entry.sub_reading = parts.next().map(str::to_string).filter(|r| !r.is_empty());
                    index += 1;
                }
            }
            "\\t" => {
                entry.see = words.get(index + 1).cloned();
                index += 1;
            }
            "\\r" => {
                entry.range = words.get(index + 1).cloned();
                index += 1;
            }
            "\\b" => entry.bold = true,
            "\\i" => entry.italic = true,
            "\\f" => {
                entry.identifier = words.get(index + 1).cloned();
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    Some(entry)
}

/// 種類.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexLayout {
    /// インデント: a subentry on a line of its own.
    Indented,
    /// 追い込み: subentries after the main entry on its line (`\r`).
    RunIn,
}

/// 言語 for the order and the headings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexLanguage {
    /// 日本語: reading order, あかさたな headings (`\z "1041"`).
    Japanese,
    /// 英語: alphabetical, A–Z headings (`\z "1033"`).
    English,
}

/// The 索引 dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexDialog {
    pub layout: IndexLayout,
    /// 段数.
    pub columns: u8,
    pub language: IndexLanguage,
    /// ページ番号を右揃えにする.
    pub right_align: bool,
    pub leader: &'static str,
    /// 見出し (`\h`): a heading before each letter's or row's entries.
    pub headings: bool,
}

impl Default for IndexDialog {
    fn default() -> Self {
        Self {
            layout: IndexLayout::Indented,
            columns: 2,
            language: IndexLanguage::Japanese,
            right_align: false,
            leader: "dot",
            headings: true,
        }
    }
}

impl IndexDialog {
    /// The `INDEX` instruction.
    pub fn instruction(&self) -> String {
        let mut instruction = String::from("INDEX");
        if self.right_align {
            instruction.push_str(" \\e \"\t\"");
        }
        if self.headings {
            let heading = match self.language {
                IndexLanguage::Japanese => "あ",
                IndexLanguage::English => "A",
            };
            instruction.push_str(&format!(" \\h \"{heading}\""));
        }
        instruction.push_str(&format!(" \\c \"{}\"", self.columns.max(1)));
        if self.layout == IndexLayout::RunIn {
            instruction.push_str(" \\r");
        }
        if self.language == IndexLanguage::Japanese {
            instruction.push_str(" \\y");
        }
        instruction.push_str(match self.language {
            IndexLanguage::Japanese => " \\z \"1041\"",
            IndexLanguage::English => " \\z \"1033\"",
        });
        instruction
    }
}

/// What an `INDEX` instruction asks for beyond the dialog's choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IndexFormat {
    pub(crate) dialog: IndexDialog,
    /// `\e`: between an entry and its first page; a tab sets the pages at
    /// the right margin.
    pub(crate) entry_separator: String,
    /// `\l`: between two pages.
    pub(crate) page_separator: String,
    /// `\g`: between the two pages of a range.
    pub(crate) range_separator: String,
    /// `\h`: the heading's text, its letter standing for each group's own.
    pub(crate) heading: Option<String>,
    /// `\f`: only the entries of this type.
    pub(crate) identifier: Option<String>,
}

impl From<&IndexDialog> for IndexFormat {
    fn from(dialog: &IndexDialog) -> Self {
        Self {
            entry_separator: if dialog.right_align { "\t" } else { ", " }.to_string(),
            page_separator: ", ".to_string(),
            range_separator: "–".to_string(),
            heading: dialog.headings.then(|| "A".to_string()),
            identifier: None,
            dialog: dialog.clone(),
        }
    }
}

impl IndexFormat {
    /// `None` for an instruction with a switch the generator does not have
    /// (`\b` a bookmark's entries, `\p` some letters, `\s` and `\d`
    /// chapter numbers).
    pub(crate) fn from_instruction(instruction: &str) -> Option<Self> {
        let words = words(instruction);
        let mut format = Self::from(&dialog_from_instruction(instruction));
        let mut index = 1;
        while index < words.len() {
            let value = words.get(index + 1);
            let set = |target: &mut String| {
                if let Some(value) = value {
                    target.clone_from(value);
                }
            };
            match words[index].to_ascii_lowercase().as_str() {
                "\\e" => set(&mut format.entry_separator),
                "\\l" => set(&mut format.page_separator),
                "\\g" => set(&mut format.range_separator),
                "\\h" => format.heading = value.cloned(),
                "\\f" => format.identifier = value.cloned(),
                "\\c" | "\\z" => {}
                "\\r" | "\\y" => {
                    index += 1;
                    continue;
                }
                _ => return None,
            }
            index += 2;
        }
        Some(format)
    }

    /// The heading over the entries filed under `group`.
    pub(crate) fn heading_text(&self, group: &str) -> Option<String> {
        let pattern = self.heading.as_deref()?;
        Some(
            match pattern.find(|ch: char| ch.is_ascii_alphabetic() || ch == 'あ') {
                Some(at) => {
                    let letter = pattern[at..].chars().next().map_or(0, char::len_utf8);
                    format!("{}{group}{}", &pattern[..at], &pattern[at + letter..])
                }
                None => pattern.to_string(),
            },
        )
    }

    pub(crate) fn lists(&self, entry: &IndexEntry) -> bool {
        // An entry without a type is of the usual one, `i`.
        let kind =
            |identifier: &Option<String>| identifier.as_deref().unwrap_or("i").to_ascii_lowercase();
        kind(&self.identifier) == kind(&entry.identifier)
    }
}

/// Katakana to hiragana and full-width to half-width, so readings sort as
/// one alphabet.
pub(crate) fn sort_key(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            'ァ'..='ヶ' => char::from_u32(ch as u32 - 0x60).unwrap_or(ch),
            '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => {
                char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
            }
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// The あかさたな row (or the letter) an entry's reading files under.
pub fn heading_of(key: &str, language: IndexLanguage) -> String {
    let Some(first) = key.chars().next() else {
        return String::new();
    };
    if first.is_ascii_alphabetic() {
        return first.to_ascii_uppercase().to_string();
    }
    if language == IndexLanguage::Japanese {
        const ROWS: [(char, char); 10] = [
            ('あ', 'お'),
            ('か', 'ご'),
            ('さ', 'ぞ'),
            ('た', 'ど'),
            ('な', 'の'),
            ('は', 'ぽ'),
            ('ま', 'も'),
            ('ゃ', 'よ'),
            ('ら', 'ろ'),
            ('ゎ', 'ん'),
        ];
        let first = match first {
            'ぁ' => 'あ',
            'ぃ' => 'い',
            'ぅ' => 'う',
            'ぇ' => 'え',
            'ぉ' => 'お',
            other => other,
        };
        for (start, end) in ROWS {
            if (start..=end).contains(&first) {
                let label = if start == 'ゃ' {
                    'や'
                } else if start == 'ゎ' {
                    'わ'
                } else {
                    start
                };
                return label.to_string();
            }
        }
    }
    if first.is_ascii_digit() || !first.is_alphanumeric() {
        return "記号".to_string();
    }
    first.to_string()
}

/// Page numbers as an index shows them: in physical page order (not the
/// labels' order, which a restart or a roman front section breaks), each
/// physical page once, a range with an en dash.
pub(crate) fn page_text(pages: &[PageRef], separator: &str) -> String {
    let mut sorted: Vec<&PageRef> = pages.iter().collect();
    sorted.sort_by_key(|page| page.0);
    let mut seen: Vec<&PageRef> = Vec::new();
    for page in sorted {
        // Two pages showing the same label across a restart are two
        // references, as the table of authorities and F9 count them; a
        // range and a single page starting on one page are two too.
        if !seen
            .iter()
            .any(|other| other.0 == page.0 && other.1 == page.1)
        {
            seen.push(page);
        }
    }
    seen.iter()
        .map(|(_, text, _, _)| text.clone())
        .collect::<Vec<_>>()
        .join(separator)
}

/// The index's lines for `entries`, with `page_of` giving a paragraph's
/// page and `range_of` a bookmark's first and last pages.
pub fn index_lines(
    entries: &[IndexEntry],
    dialog: &IndexDialog,
    page_of: &dyn Fn(usize) -> Option<PageAt>,
    range_of: &dyn Fn(&str) -> Option<(PageAt, PageAt)>,
) -> Vec<FieldBlockLine> {
    formatted_index_lines(entries, &IndexFormat::from(dialog), page_of, range_of)
}

pub(crate) fn formatted_index_lines(
    entries: &[IndexEntry],
    format: &IndexFormat,
    page_of: &dyn Fn(usize) -> Option<PageAt>,
    range_of: &dyn Fn(&str) -> Option<(PageAt, PageAt)>,
) -> Vec<FieldBlockLine> {
    let dialog = &format.dialog;
    // main → (reading, main pages, sub → (reading, pages), see)
    #[derive(Default)]
    struct Main {
        reading: Option<String>,
        pages: Vec<PageRef>,
        see: Vec<String>,
        subs: BTreeMap<String, SubEntry>,
    }
    let mut mains: BTreeMap<String, Main> = BTreeMap::new();
    for entry in entries.iter().filter(|entry| format.lists(entry)) {
        let page = match &entry.range {
            // A range on one physical page collapses to it. One that
            // crosses a numbering restart ("ii–1") is written as is: what
            // Word writes there is unverified.
            Some(bookmark) => range_of(bookmark).map(|((first, from), (last, to))| {
                if first == last {
                    (first, from)
                } else {
                    (first, format!("{from}{}{to}", format.range_separator))
                }
            }),
            None => page_of(entry.paragraph),
        };
        let main = mains.entry(entry.main.clone()).or_default();
        if main.reading.is_none() {
            main.reading = entry.main_reading.clone();
        }
        let (pages, see) = match &entry.sub {
            Some(sub) => {
                let slot = main.subs.entry(sub.clone()).or_default();
                if slot.0.is_none() {
                    slot.0 = entry.sub_reading.clone();
                }
                (&mut slot.1, &mut slot.2)
            }
            None => (&mut main.pages, &mut main.see),
        };
        match &entry.see {
            Some(target) => {
                if !see.contains(target) {
                    see.push(target.clone());
                }
            }
            None => {
                if let Some((physical, text)) = page {
                    pages.push((physical, text, entry.bold, entry.italic));
                }
            }
        }
    }
    let order_key = |text: &str, reading: &Option<String>| match dialog.language {
        IndexLanguage::Japanese => sort_key(reading.as_deref().unwrap_or(text)),
        IndexLanguage::English => text.to_lowercase(),
    };
    let mut sorted: Vec<(String, String, Main)> = mains
        .into_iter()
        .map(|(text, main)| (order_key(&text, &main.reading), text, main))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let separator = (format.entry_separator != "\t").then(|| format.entry_separator.clone());
    let numbers = |pages: &[PageRef], see: &[String]| -> Option<String> {
        let mut text = page_text(pages, &format.page_separator);
        for target in see {
            if !text.is_empty() {
                text.push_str("; ");
            }
            text.push_str(target);
        }
        (!text.is_empty()).then_some(text)
    };
    let line = |text: String, page: Option<String>, level: u8| FieldBlockLine {
        text,
        separator: if page
            .as_deref()
            .is_some_and(|page| page.starts_with('→') || page.contains("参照"))
        {
            Some(" ".to_string())
        } else {
            separator.clone()
        },
        page,
        leader: Some(dialog.leader.to_string()),
        indent: 10.5 * f32::from(level.saturating_sub(1) + 1),
        hanging: 10.5,
        style: Some(format!("Index{level}")),
        ..FieldBlockLine::default()
    };
    let mut lines = Vec::new();
    let mut last_heading = None;
    for (key, text, main) in sorted {
        if format.heading.is_some() {
            let heading = heading_of(&key, dialog.language);
            if last_heading.as_ref() != Some(&heading) {
                lines.push(FieldBlockLine {
                    text: format.heading_text(&heading).unwrap_or_default(),
                    bold: true,
                    space_before: if lines.is_empty() { 0.0 } else { 6.0 },
                    style: Some("IndexHeading".to_string()),
                    ..FieldBlockLine::default()
                });
                last_heading = Some(heading);
            }
        }
        let mut subs: Vec<(String, String, SubEntry)> = main
            .subs
            .into_iter()
            .map(|(sub, value)| (order_key(&sub, &value.0), sub, value))
            .collect();
        subs.sort_by(|a, b| a.0.cmp(&b.0));
        match dialog.layout {
            IndexLayout::Indented => {
                lines.push(line(text, numbers(&main.pages, &main.see), 1));
                for (_, sub, (_, pages, see)) in subs {
                    lines.push(line(sub, numbers(&pages, &see), 2));
                }
            }
            IndexLayout::RunIn => {
                let mut run_in = text;
                if let Some(numbers) = numbers(&main.pages, &main.see) {
                    run_in.push_str(&format.entry_separator);
                    run_in.push_str(&numbers);
                }
                for (index, (_, sub, (_, pages, see))) in subs.into_iter().enumerate() {
                    run_in.push_str(if index == 0 { ": " } else { "; " });
                    run_in.push_str(&sub);
                    if let Some(numbers) = numbers(&pages, &see) {
                        run_in.push_str(&format.entry_separator);
                        run_in.push_str(&numbers);
                    }
                }
                lines.push(line(run_in, None, 1));
            }
        }
    }
    lines
}

/// 引用文献の分類 Word for Mac lists, by `\c` number.
pub const TOA_CATEGORIES: [&str; 7] = [
    "判例",
    "法令",
    "その他の資料",
    "規則",
    "論文",
    "規約",
    "憲法規定",
];

/// The 引用文の登録 dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkCitationDialog {
    /// 長い引用文.
    pub long: String,
    /// 短い引用文.
    pub short: String,
    /// 1-based category.
    pub category: u8,
}

impl MarkCitationDialog {
    pub fn instruction(&self) -> Result<String, String> {
        let clean = |text: &str| text.replace(['"', '\\'], "").trim().to_string();
        let long = clean(&self.long);
        if long.is_empty() {
            return Err("引用文を入力してください".to_string());
        }
        let short = clean(&self.short);
        let short = if short.is_empty() {
            long.clone()
        } else {
            short
        };
        Ok(format!(
            "TA \\l \"{long}\" \\s \"{short}\" \\c {}",
            self.category.clamp(1, 16)
        ))
    }
}

/// A citation marked for the table of authorities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorityEntry {
    pub long: Option<String>,
    pub short: Option<String>,
    pub category: u8,
    pub paragraph: usize,
}

pub fn parse_authority(instruction: &str, paragraph: usize) -> Option<AuthorityEntry> {
    let words = words(instruction);
    if !words.first()?.eq_ignore_ascii_case("TA") {
        return None;
    }
    let mut entry = AuthorityEntry {
        long: None,
        short: None,
        category: 1,
        paragraph,
    };
    let mut index = 1;
    while index < words.len() {
        match words[index].to_ascii_lowercase().as_str() {
            "\\l" => {
                entry.long = words.get(index + 1).cloned();
                index += 1;
            }
            "\\s" => {
                entry.short = words.get(index + 1).cloned();
                index += 1;
            }
            "\\c" => {
                entry.category = words
                    .get(index + 1)
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(1);
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    Some(entry)
}

/// The 引用文献一覧 dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthoritiesDialog {
    /// The category, or every one (`None`).
    pub category: Option<u8>,
    /// "前掲" (passim) for a citation on five pages or more (`\p`).
    pub passim: bool,
    pub leader: &'static str,
}

impl Default for AuthoritiesDialog {
    fn default() -> Self {
        Self {
            category: None,
            passim: true,
            leader: "dot",
        }
    }
}

/// The table of authorities' blocks: one per category, each its heading
/// (`\h`) and its citations, long form, with their pages' labels in
/// physical page order.
pub fn authorities_lines(
    entries: &[AuthorityEntry],
    category: u8,
    dialog: &AuthoritiesDialog,
    page_of: &dyn Fn(usize) -> Option<PageAt>,
) -> Vec<FieldBlockLine> {
    let format = AuthoritiesFormat {
        category,
        passim: dialog.passim.then_some(PASSIM_JAPANESE),
        heading: true,
        leader: dialog.leader,
        entry_separator: None,
        page_separator: ", ".to_string(),
    };
    formatted_authorities_lines(entries, &format, page_of)
}

pub(crate) const PASSIM_JAPANESE: &str = "前掲";

/// What a `TOA` instruction asks for.
pub(crate) struct AuthoritiesFormat {
    /// `\c`.
    pub(crate) category: u8,
    /// `\p`: what stands for five pages or more.
    pub(crate) passim: Option<&'static str>,
    /// `\h`: the category's name over its citations.
    pub(crate) heading: bool,
    pub(crate) leader: &'static str,
    /// `\e`: between a citation and its first page, when not a tab.
    pub(crate) entry_separator: Option<String>,
    /// `\l`: between two pages.
    pub(crate) page_separator: String,
}

impl AuthoritiesFormat {
    /// `None` for a switch the generator does not have (`\b`, `\d`, `\g`,
    /// `\s`) and for a category Word does not number.
    pub(crate) fn from_instruction(instruction: &str, japanese: bool) -> Option<Self> {
        let words = words(instruction);
        let mut format = Self {
            category: 1,
            passim: None,
            heading: false,
            leader: "dot",
            entry_separator: None,
            page_separator: ", ".to_string(),
        };
        let mut index = 1;
        while index < words.len() {
            let value = words.get(index + 1);
            index += match words[index].to_ascii_lowercase().as_str() {
                "\\h" => {
                    format.heading = true;
                    1
                }
                "\\p" => {
                    format.passim = Some(if japanese { PASSIM_JAPANESE } else { "passim" });
                    1
                }
                // Whether the entries keep their marks' own formatting.
                "\\f" => 1,
                "\\c" => {
                    format.category = value?.parse().ok().filter(|category| *category > 0)?;
                    2
                }
                "\\e" => {
                    format.entry_separator = value.filter(|value| *value != "\t").cloned();
                    2
                }
                "\\l" => {
                    format.page_separator.clone_from(value?);
                    2
                }
                _ => return None,
            };
        }
        Some(format)
    }
}

pub(crate) fn formatted_authorities_lines(
    entries: &[AuthorityEntry],
    format: &AuthoritiesFormat,
    page_of: &dyn Fn(usize) -> Option<PageAt>,
) -> Vec<FieldBlockLine> {
    let category = format.category;
    // A short-form citation (`TA \s`) counts for the long one it shortens.
    let mut long_of_short: BTreeMap<String, String> = BTreeMap::new();
    for entry in entries {
        if let (Some(long), Some(short)) = (&entry.long, &entry.short) {
            long_of_short.insert(short.clone(), long.clone());
        }
    }
    let mut citations: BTreeMap<String, Vec<PageAt>> = BTreeMap::new();
    for entry in entries {
        let long = entry.long.clone().or_else(|| {
            entry
                .short
                .as_ref()
                .and_then(|short| long_of_short.get(short).cloned())
        });
        let Some(long) = long else {
            continue;
        };
        let category_of = entries
            .iter()
            .find(|other| other.long.as_ref() == Some(&long))
            .map_or(entry.category, |other| other.category);
        if category_of != category {
            continue;
        }
        let pages = citations.entry(long).or_default();
        if let Some(page) = page_of(entry.paragraph) {
            if !pages.iter().any(|(physical, _)| *physical == page.0) {
                pages.push(page);
            }
        }
    }
    let mut lines = Vec::new();
    if format.heading {
        lines.push(FieldBlockLine {
            text: TOA_CATEGORIES
                .get(category as usize - 1)
                .copied()
                .unwrap_or("その他")
                .to_string(),
            bold: true,
            style: Some("TOAHeading".to_string()),
            ..FieldBlockLine::default()
        });
    }
    for (long, mut pages) in citations {
        pages.sort_unstable_by_key(|(physical, _)| *physical);
        let page = match format.passim {
            Some(passim) if pages.len() >= 5 => passim.to_string(),
            _ => pages
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>()
                .join(&format.page_separator),
        };
        lines.push(FieldBlockLine {
            text: long,
            page: Some(page),
            separator: format.entry_separator.clone(),
            leader: Some(format.leader.to_string()),
            style: Some("TableofAuthorities".to_string()),
            hanging: 10.5,
            indent: 10.5,
            ..FieldBlockLine::default()
        });
    }
    lines
}

/// Whether [`generated_lines`] makes an `INDEX` or `TOA` result as its
/// instruction asks.
pub(crate) fn generates(instruction: &str) -> bool {
    match words(instruction).first() {
        Some(name) if name.eq_ignore_ascii_case("INDEX") => {
            IndexFormat::from_instruction(instruction).is_some()
        }
        Some(name) if name.eq_ignore_ascii_case("TOA") => {
            AuthoritiesFormat::from_instruction(instruction, true).is_some()
        }
        _ => false,
    }
}

/// The lines of an `INDEX` or `TOA` field in `document` as its instruction
/// asks for them, each page from `page_of`. `None` for an instruction it
/// does not generate ([`generates`]) and when no entry is marked for it.
pub(crate) fn generated_lines(
    document: &WordDocument,
    instruction: &str,
    japanese: bool,
    page_of: &dyn Fn(usize) -> Option<PageAt>,
) -> Option<Vec<FieldBlockLine>> {
    let lines = if words(instruction).first()?.eq_ignore_ascii_case("INDEX") {
        let range_of = |name: &str| {
            let start = document.bookmark_position(name)?;
            let end = document.bookmark_end_position(name).unwrap_or(start);
            Some((page_of(start.paragraph)?, page_of(end.paragraph)?))
        };
        formatted_index_lines(
            &field_entries(document),
            &IndexFormat::from_instruction(instruction)?,
            page_of,
            &range_of,
        )
    } else {
        formatted_authorities_lines(
            &authority_entries(document),
            &AuthoritiesFormat::from_instruction(instruction, japanese)?,
            page_of,
        )
    };
    lines
        .iter()
        .any(|line| line.page.is_some() || line.style.as_deref() == Some("Index1"))
        .then_some(lines)
}

pub(crate) fn field_entries(document: &WordDocument) -> Vec<IndexEntry> {
    document
        .inline_fields("XE")
        .into_iter()
        .filter_map(|field| parse_entry(&field.instruction, field.paragraph))
        .collect()
}

pub(crate) fn authority_entries(document: &WordDocument) -> Vec<AuthorityEntry> {
    document
        .inline_fields("TA")
        .into_iter()
        .filter_map(|field| parse_authority(&field.instruction, field.paragraph))
        .collect()
}

/// The dialog an `INDEX` instruction was built from.
pub fn dialog_from_instruction(instruction: &str) -> IndexDialog {
    let words = words(instruction);
    let mut dialog = IndexDialog {
        layout: IndexLayout::Indented,
        columns: 1,
        language: IndexLanguage::English,
        right_align: false,
        leader: "dot",
        headings: false,
    };
    let mut index = 1;
    while index < words.len() {
        match words[index].to_ascii_lowercase().as_str() {
            "\\c" => {
                dialog.columns = words
                    .get(index + 1)
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(1);
                index += 1;
            }
            "\\e" => {
                dialog.right_align = words.get(index + 1).is_some_and(|e| e.contains('\t'));
                index += 1;
            }
            "\\h" => {
                dialog.headings = true;
                index += 1;
            }
            "\\r" => dialog.layout = IndexLayout::RunIn,
            "\\y" => dialog.language = IndexLanguage::Japanese,
            "\\z" => {
                if words.get(index + 1).is_some_and(|z| z == "1041") {
                    dialog.language = IndexLanguage::Japanese;
                }
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    dialog
}
