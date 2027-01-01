use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};

/// 表の中での位置 (0 始まり)。
///
/// 入れ子の表があるので 1 段ぶんを表す。`table` は「その階層で何番目の表か」で、
/// 本文直下なら本文中の通し番号、セルの中ならそのセルの中での通し番号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct TableCoord {
    pub table: usize,
    pub row: usize,
    pub cell: usize,
}

/// 開いている表 1 つぶんの数え上げ。
#[derive(Debug)]
struct TableFrame {
    index: usize,
    row: usize,
    cell: usize,
    /// このセルの中で開いた表の数。入れ子の表に通し番号を振るのに使う。
    nested: usize,
    /// The changes open where the row began; a deleted row adds its own.
    changes: usize,
}

impl TableFrame {
    fn coord(&self) -> TableCoord {
        TableCoord {
            table: self.index,
            row: self.row,
            cell: self.cell,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphData {
    pub segments: Vec<TextSegment>,
    pub numbering: Option<ParagraphNumbering>,
    /// The numbering before the last formatting change, until the paragraph ends.
    previous_numbering: Option<ParagraphNumbering>,
    pub numbering_text: String,
    pub accepted_numbering_text: String,
    pub in_table: bool,
    /// 表の中での位置。外側の表から順に積む。表の外なら空。
    pub table_path: Vec<TableCoord>,
    pub in_textbox: bool,
    pub in_shape: bool,
    pub para_id: Option<String>,
    pub style_id: Option<String>,
}

impl ParagraphData {
    pub fn new(
        in_table: bool,
        table_path: Vec<TableCoord>,
        in_textbox: bool,
        in_shape: bool,
    ) -> Self {
        Self {
            segments: Vec::new(),
            numbering: None,
            previous_numbering: None,
            numbering_text: String::new(),
            accepted_numbering_text: String::new(),
            in_table,
            table_path,
            in_textbox,
            in_shape,
            para_id: None,
            style_id: None,
        }
    }

    pub fn add_text(&mut self, text: &str, kind: TextSegmentKind) {
        if text.is_empty() {
            return;
        }

        if let Some(last) = self.segments.last_mut()
            && last.kind == kind
        {
            last.content.push_str(text);
            return;
        }

        self.segments.push(TextSegment {
            kind,
            content: text.to_string(),
        });
    }

    pub fn add_owned_text(&mut self, text: String, kind: TextSegmentKind) {
        if text.is_empty() {
            return;
        }

        if let Some(last) = self.segments.last_mut()
            && last.kind == kind
        {
            last.content.push_str(&text);
            return;
        }

        self.segments.push(TextSegment {
            kind,
            content: text,
        });
    }

    pub fn ensure_numbering(&mut self) -> &mut ParagraphNumbering {
        if self.numbering.is_none() {
            self.numbering = Some(ParagraphNumbering {
                num_id: String::new(),
                level: 0,
            });
        }
        self.numbering.as_mut().unwrap()
    }

    pub fn set_numbering_id(&mut self, num_id: String) {
        let numbering = self.ensure_numbering();
        numbering.num_id = num_id;
    }

    pub fn set_numbering_level(&mut self, level: u32) {
        let numbering = self.ensure_numbering();
        numbering.level = level;
    }

    pub fn is_removed_after_accept(&self) -> bool {
        if self.segments.is_empty() {
            return false;
        }

        !self
            .segments
            .iter()
            .any(|segment| segment.kind != TextSegmentKind::Deleted && !segment.content.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphNumbering {
    pub num_id: String,
    pub level: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSegment {
    pub kind: TextSegmentKind,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSegmentKind {
    Normal,
    Inserted,
    Deleted,
}

#[derive(Clone, Copy)]
enum TextElement {
    Text,
    DelText,
}

#[derive(Clone, Copy)]
enum ShapeContext {
    VShape,
    WordShape,
}

#[derive(Clone, Copy)]
enum TextBoxContext {
    WordTextBox,
    VmlTextBox,
}

#[derive(Clone, Copy)]
enum ChangeContext {
    Inserted,
    Deleted,
}

pub fn parse_document(xml: &str) -> Result<Vec<ParagraphData>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut paragraphs = Vec::new();
    let mut current_paragraph: Option<ParagraphData> = None;
    // Paragraphs waiting for the text box inside them to end. A text box sits in
    // a run of its host paragraph, whose own text goes on after it.
    let mut host_paragraphs: Vec<Option<ParagraphData>> = Vec::new();
    // Inside `w:tabs`, where `w:tab` defines a tab stop and is not a character.
    let mut in_tab_stops = false;
    // Inside `w:trPr`, where `w:del` says the whole row was deleted.
    let mut in_row_properties = false;

    let mut change_stack: Vec<ChangeContext> = Vec::new();
    let mut table_stack: Vec<TableFrame> = Vec::new();
    // 本文直下に現れた表の数。入れ子は各フレームが自分で数える。
    let mut body_tables = 0usize;
    let mut textbox_stack: Vec<TextBoxContext> = Vec::new();
    let mut shape_stack: Vec<ShapeContext> = Vec::new();

    let mut current_text_element: Option<TextElement> = None;
    let mut preserve_space = false;
    // The style and numbering read so far, while `w:pPrChange` is giving those
    // the paragraph had before its formatting changed.
    let mut current_format = None;
    // The tag before this one ended an `mc:Choice`.
    let mut after_choice = false;

    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| format!("document.xml の解析に失敗しました: {e}"))?;
        let follows_choice = after_choice;
        match &event {
            Event::Start(_) => after_choice = false,
            Event::End(e) => after_choice = e.name().as_ref() == b"mc:Choice",
            Event::Empty(e) => after_choice = e.name().as_ref() == b"mc:Choice",
            _ => {}
        }
        match event {
            // The same content again, for applications that cannot read the
            // `mc:Choice`.
            Event::Start(ref e) if follows_choice && e.name().as_ref() == b"mc:Fallback" => {
                let end = e.to_end().into_owned();
                reader
                    .read_to_end_into(end.name(), &mut Vec::new())
                    .map_err(|e| format!("document.xml の解析に失敗しました: {e}"))?;
            }
            Event::Start(ref e) => match e.name().as_ref() {
                b"w:tbl" => {
                    let index = match table_stack.last_mut() {
                        Some(parent) => {
                            let index = parent.nested;
                            parent.nested += 1;
                            index
                        }
                        None => {
                            let index = body_tables;
                            body_tables += 1;
                            index
                        }
                    };
                    table_stack.push(TableFrame {
                        index,
                        row: 0,
                        cell: 0,
                        nested: 0,
                        changes: change_stack.len(),
                    });
                }
                b"w:tr" => {
                    if let Some(frame) = table_stack.last_mut() {
                        frame.cell = 0;
                        frame.changes = change_stack.len();
                    }
                }
                b"w:trPr" => in_row_properties = true,
                b"w:tc" => {
                    // セルに入るたび、その中で開く表の数え直し。
                    if let Some(frame) = table_stack.last_mut() {
                        frame.nested = 0;
                    }
                }
                b"w:txbxContent" => {
                    textbox_stack.push(TextBoxContext::WordTextBox);
                    host_paragraphs.push(current_paragraph.take());
                }
                b"w:tabs" => in_tab_stops = true,
                b"w:pPrChange" => {
                    if let Some(para) = current_paragraph.as_mut() {
                        current_format = Some((para.style_id.take(), para.numbering.take()));
                    }
                }
                b"v:textbox" => textbox_stack.push(TextBoxContext::VmlTextBox),
                b"w:shape" => shape_stack.push(ShapeContext::WordShape),
                b"v:shape" => shape_stack.push(ShapeContext::VShape),
                b"wps:sp" | b"wps:cxnSp" | b"wps:grpSp" | b"wpg:sp" => {
                    shape_stack.push(ShapeContext::WordShape)
                }
                b"w:p" => {
                    current_paragraph = Some(open_paragraph(
                        e,
                        &table_stack,
                        &textbox_stack,
                        &shape_stack,
                    ));
                }
                b"w:pStyle" => {
                    if let Some(para) = current_paragraph.as_mut()
                        && let Some(val) = attr_value(e, b"w:val")
                    {
                        para.style_id = Some(val);
                    }
                }
                b"w:numId" => {
                    if let Some(para) = current_paragraph.as_mut()
                        && let Some(val) = attr_value(e, b"w:val")
                    {
                        para.set_numbering_id(val);
                    }
                }
                b"w:ilvl" => {
                    if let Some(para) = current_paragraph.as_mut()
                        && let Some(level) = attr_value(e, b"w:val")
                        && let Ok(parsed) = level.parse::<u32>()
                    {
                        para.set_numbering_level(parsed);
                    }
                }
                b"w:numPr" => {
                    if let Some(para) = current_paragraph.as_mut() {
                        para.ensure_numbering();
                    }
                }
                b"w:ins" => change_stack.push(ChangeContext::Inserted),
                b"w:del" | b"w:moveFrom" => {
                    change_stack.push(ChangeContext::Deleted);
                    if in_row_properties {
                        // Once for the element, once for the rest of the row.
                        change_stack.push(ChangeContext::Deleted);
                    }
                }
                b"w:t" => {
                    current_text_element = Some(TextElement::Text);
                    preserve_space = has_space_preserve(e);
                }
                b"w:delText" => {
                    current_text_element = Some(TextElement::DelText);
                    preserve_space = has_space_preserve(e);
                }
                name @ (b"w:tab" | b"w:ptab" | b"w:br" | b"w:cr" | b"w:noBreakHyphen")
                    if !in_tab_stops =>
                {
                    if let Some(para) = current_paragraph.as_mut() {
                        let kind = current_change(&change_stack);
                        para.add_text(character_of(name), kind);
                    }
                }
                b"w:sym" => {
                    if let Some(para) = current_paragraph.as_mut()
                        && let Some(ch) = attr_value(e, b"w:char")
                    {
                        let kind = current_change(&change_stack);
                        para.add_text(&ch, kind);
                    }
                }
                _ => {}
            },
            Event::Empty(ref e) => {
                match e.name().as_ref() {
                    // 中身の無い <w:tbl/> は始まりと終わりが同時に来たのと同じで、
                    // 段落を 1 つも含まない。以前は深さを足すだけで戻していなかった
                    // ため、これ以降の段落がすべて表の中と判定されていた。
                    b"w:tbl" => {}
                    // `<w:p/>` is an empty paragraph just as `<w:p></w:p>` is. The
                    // end event below closes it.
                    b"w:p" => {
                        current_paragraph = Some(open_paragraph(
                            e,
                            &table_stack,
                            &textbox_stack,
                            &shape_stack,
                        ));
                    }
                    // The row's text is deleted whether its runs say so or not.
                    b"w:del" if in_row_properties => {
                        change_stack.push(ChangeContext::Deleted);
                        continue;
                    }
                    // An empty mark in `w:rPr` or `w:trPr` says the paragraph mark or
                    // the row was inserted or deleted. It encloses no text, so it
                    // must not end the change around it.
                    b"w:ins" | b"w:del" | b"w:moveFrom" => continue,
                    name @ (b"w:tab" | b"w:ptab" | b"w:br" | b"w:cr" | b"w:noBreakHyphen")
                        if !in_tab_stops =>
                    {
                        if let Some(para) = current_paragraph.as_mut() {
                            let kind = current_change(&change_stack);
                            para.add_text(character_of(name), kind);
                        }
                    }
                    b"w:pStyle" => {
                        if let Some(para) = current_paragraph.as_mut()
                            && let Some(val) = attr_value(e, b"w:val")
                        {
                            para.style_id = Some(val);
                        }
                    }
                    b"w:numId" => {
                        if let Some(para) = current_paragraph.as_mut()
                            && let Some(val) = attr_value(e, b"w:val")
                        {
                            para.set_numbering_id(val);
                        }
                    }
                    b"w:ilvl" => {
                        if let Some(para) = current_paragraph.as_mut()
                            && let Some(level) = attr_value(e, b"w:val")
                            && let Ok(parsed) = level.parse::<u32>()
                        {
                            para.set_numbering_level(parsed);
                        }
                    }
                    b"w:sym" => {
                        if let Some(para) = current_paragraph.as_mut()
                            && let Some(ch) = attr_value(e, b"w:char")
                        {
                            let kind = current_change(&change_stack);
                            para.add_text(&ch, kind);
                        }
                    }
                    _ => {}
                }

                handle_end_event(
                    e.name().as_ref(),
                    &mut current_paragraph,
                    &mut paragraphs,
                    &mut table_stack,
                    &mut textbox_stack,
                    &mut shape_stack,
                    &mut change_stack,
                    &mut current_text_element,
                );
            }
            Event::End(ref e) => {
                match e.name().as_ref() {
                    b"w:tabs" => in_tab_stops = false,
                    b"w:pPrChange" => {
                        if let Some(para) = current_paragraph.as_mut()
                            && let Some((style_id, numbering)) = current_format.take()
                        {
                            para.style_id = style_id;
                            para.previous_numbering =
                                std::mem::replace(&mut para.numbering, numbering);
                        }
                    }
                    b"w:trPr" => in_row_properties = false,
                    b"w:txbxContent" => {
                        current_paragraph = host_paragraphs.pop().flatten();
                    }
                    _ => {}
                }
                handle_end_event(
                    e.name().as_ref(),
                    &mut current_paragraph,
                    &mut paragraphs,
                    &mut table_stack,
                    &mut textbox_stack,
                    &mut shape_stack,
                    &mut change_stack,
                    &mut current_text_element,
                );
            }
            Event::Text(e) => {
                handle_text_event(
                    &reader,
                    e,
                    preserve_space,
                    current_text_element,
                    &mut current_paragraph,
                    &change_stack,
                )?;
            }
            Event::CData(e) => {
                handle_cdata_event(
                    &reader,
                    e,
                    preserve_space,
                    current_text_element,
                    &mut current_paragraph,
                    &change_stack,
                )?;
            }
            Event::Eof => break,
            _ => {}
        }

        buf.clear();
    }

    Ok(paragraphs)
}

fn open_paragraph(
    e: &BytesStart,
    table_stack: &[TableFrame],
    textbox_stack: &[TextBoxContext],
    shape_stack: &[ShapeContext],
) -> ParagraphData {
    let mut para = ParagraphData::new(
        !table_stack.is_empty(),
        table_stack.iter().map(TableFrame::coord).collect(),
        !textbox_stack.is_empty(),
        !shape_stack.is_empty(),
    );
    para.para_id = attr_value(e, b"w:paraId")
        .or_else(|| attr_value(e, b"w14:paraId"))
        .or_else(|| attr_value(e, b"w15:paraId"));
    para
}

#[allow(clippy::too_many_arguments)]
fn handle_end_event(
    name: &[u8],
    current_paragraph: &mut Option<ParagraphData>,
    paragraphs: &mut Vec<ParagraphData>,
    table_stack: &mut Vec<TableFrame>,
    textbox_stack: &mut Vec<TextBoxContext>,
    shape_stack: &mut Vec<ShapeContext>,
    change_stack: &mut Vec<ChangeContext>,
    current_text_element: &mut Option<TextElement>,
) {
    match name {
        b"w:p" => {
            if let Some(mut para) = current_paragraph.take() {
                // Deleting a list paragraph can take its numbering first. It is
                // shown with the number it had.
                let previous = para.previous_numbering.take();
                if para.numbering.is_none() && para.is_removed_after_accept() {
                    para.numbering = previous;
                }
                if let Some(numbering) = para.numbering.as_ref()
                    && numbering.num_id.is_empty()
                {
                    para.numbering = None;
                }
                paragraphs.push(para);
            }
        }
        b"w:tbl" => {
            table_stack.pop();
        }
        b"w:tr" => {
            if let Some(frame) = table_stack.last_mut() {
                frame.row += 1;
                change_stack.truncate(frame.changes);
            }
        }
        b"w:tc" => {
            if let Some(frame) = table_stack.last_mut() {
                frame.cell += 1;
            }
        }
        b"w:txbxContent" | b"v:textbox" => {
            textbox_stack.pop();
        }
        b"w:shape" | b"v:shape" | b"wps:sp" | b"wps:cxnSp" | b"wps:grpSp" | b"wpg:sp" => {
            shape_stack.pop();
        }
        b"w:ins" | b"w:del" | b"w:moveFrom" => {
            change_stack.pop();
        }
        b"w:t" | b"w:delText" => {
            *current_text_element = None;
        }
        _ => {}
    }
}

fn handle_text_event(
    reader: &Reader<&[u8]>,
    event: quick_xml::events::BytesText<'_>,
    preserve_space: bool,
    current_text_element: Option<TextElement>,
    current_paragraph: &mut Option<ParagraphData>,
    change_stack: &[ChangeContext],
) -> Result<(), String> {
    if current_text_element.is_none() {
        return Ok(());
    }

    if let Some(para) = current_paragraph.as_mut() {
        let mut text = decode_text(reader, event)?;
        if !preserve_space {
            text.retain(|ch| ch != '\r');
        }
        if !text.is_empty() {
            let kind = current_change(change_stack);
            para.add_owned_text(text, kind);
        }
    }

    Ok(())
}

fn handle_cdata_event(
    reader: &Reader<&[u8]>,
    event: quick_xml::events::BytesCData<'_>,
    preserve_space: bool,
    current_text_element: Option<TextElement>,
    current_paragraph: &mut Option<ParagraphData>,
    change_stack: &[ChangeContext],
) -> Result<(), String> {
    if current_text_element.is_none() {
        return Ok(());
    }

    if let Some(para) = current_paragraph.as_mut() {
        let mut text = decode_cdata(reader, event)?;
        if !preserve_space {
            text.retain(|ch| ch != '\r');
        }
        if !text.is_empty() {
            let kind = current_change(change_stack);
            para.add_owned_text(text, kind);
        }
    }

    Ok(())
}

fn current_change(stack: &[ChangeContext]) -> TextSegmentKind {
    // What is inserted in something deleted goes with it.
    if stack
        .iter()
        .any(|change| matches!(change, ChangeContext::Deleted))
    {
        return TextSegmentKind::Deleted;
    }
    match stack.last() {
        Some(ChangeContext::Inserted) => TextSegmentKind::Inserted,
        _ => TextSegmentKind::Normal,
    }
}

/// The character an element without text stands for.
fn character_of(name: &[u8]) -> &'static str {
    match name {
        b"w:tab" | b"w:ptab" => "\t",
        b"w:noBreakHyphen" => "\u{2011}",
        _ => "\n",
    }
}

fn attr_value(e: &BytesStart, key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == key {
            return Some(String::from_utf8_lossy(&attr.value).to_string());
        }
    }
    None
}

fn has_space_preserve(e: &BytesStart) -> bool {
    e.attributes()
        .flatten()
        .any(|attr| attr.key.as_ref() == b"xml:space" && attr.value.as_ref() == b"preserve")
}

fn decode_text(
    _reader: &Reader<&[u8]>,
    event: quick_xml::events::BytesText<'_>,
) -> Result<String, String> {
    let decoded = event
        .decode()
        .map_err(|e| format!("テキストのデコードに失敗しました: {e}"))?;
    unescape(decoded.as_ref())
        .map(|cow| cow.into_owned())
        .map_err(|e| format!("テキストのデコードに失敗しました: {e}"))
}

fn decode_cdata(
    reader: &Reader<&[u8]>,
    event: quick_xml::events::BytesCData<'_>,
) -> Result<String, String> {
    reader
        .decoder()
        .decode(event.as_ref())
        .map(|cow| cow.into_owned())
        .map_err(|e| format!("テキストのデコードに失敗しました: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(body: &str) -> Vec<String> {
        parse_document(&format!("<w:document><w:body>{body}</w:body></w:document>"))
            .unwrap()
            .iter()
            .map(|para| para.segments.iter().map(|s| s.content.as_str()).collect())
            .collect()
    }

    #[test]
    fn a_paragraph_keeps_its_text_around_a_text_box() {
        let body = concat!(
            "<w:p><w:r><w:t>before</w:t></w:r>",
            "<w:r><w:txbxContent><w:p><w:r><w:t>inside</w:t></w:r></w:p></w:txbxContent></w:r>",
            "<w:r><w:t> after</w:t></w:r></w:p>",
        );
        assert_eq!(texts(body), ["inside", "before after"]);
    }

    #[test]
    fn the_text_of_a_deleted_row_is_deleted() {
        for mark in ["<w:del/>", "<w:del></w:del>"] {
            let body = format!(
                "<w:tbl><w:tr><w:trPr>{mark}</w:trPr><w:tc><w:p><w:r><w:t>gone</w:t></w:r>\
                 <w:ins><w:r><w:t>too</w:t></w:r></w:ins></w:p></w:tc></w:tr>\
                 <w:tr><w:tc><w:p><w:r><w:t>kept</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
                 <w:p><w:r><w:t>after</w:t></w:r></w:p>"
            );
            let xml = format!("<w:document><w:body>{body}</w:body></w:document>");
            let removed: Vec<bool> = parse_document(&xml)
                .unwrap()
                .iter()
                .map(ParagraphData::is_removed_after_accept)
                .collect();
            assert_eq!(removed, [true, false, false], "{mark}");
        }
    }

    #[test]
    fn a_text_box_is_read_once() {
        let content = |text: &str| {
            format!("<w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent>")
        };
        let (choice, fallback) = (content("box"), content("copy"));
        assert_eq!(
            texts(&format!(
                "<w:p><w:r><mc:AlternateContent><mc:Choice>{choice}</mc:Choice>\
                 <mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent></w:r></w:p>"
            )),
            ["box", ""]
        );
        assert_eq!(
            texts(&format!(
                "<w:p><w:r><mc:AlternateContent><mc:Fallback>{fallback}</mc:Fallback>\
                 </mc:AlternateContent></w:r></w:p>"
            )),
            ["copy", ""]
        );
    }

    #[test]
    fn the_formatting_before_a_change_is_not_the_current_one() {
        let paragraphs = parse_document(concat!(
            r#"<w:document><w:p><w:pPr><w:pStyle w:val="New"/><w:pPrChange><w:pPr>"#,
            r#"<w:pStyle w:val="Old"/><w:numPr><w:numId w:val="1"/></w:numPr>"#,
            "</w:pPr></w:pPrChange></w:pPr></w:p></w:document>",
        ))
        .unwrap();
        assert_eq!(paragraphs[0].style_id.as_deref(), Some("New"));
        assert_eq!(paragraphs[0].numbering, None);
    }

    #[test]
    fn characters_written_as_elements_are_text() {
        let body =
            "<w:p><w:r><w:t>a</w:t><w:noBreakHyphen/><w:t>b</w:t><w:cr/><w:ptab/></w:r></w:p>";
        assert_eq!(texts(body), ["a\u{2011}b\n\t"]);
    }

    #[test]
    fn a_field_instruction_is_not_text() {
        let body = "<w:p><w:r><w:instrText> PAGEREF _Toc1 </w:instrText></w:r><w:r><w:t>3</w:t></w:r></w:p>";
        assert_eq!(texts(body), ["3"]);
    }

    #[test]
    fn a_self_closed_paragraph_counts_as_an_empty_one() {
        assert_eq!(texts("<w:p/><w:p></w:p>"), ["", ""]);
    }

    #[test]
    fn a_tab_stop_is_not_a_tab_character() {
        let body = r#"<w:p><w:pPr><w:tabs><w:tab w:pos="1"/></w:tabs></w:pPr><w:r><w:t>a</w:t><w:tab/></w:r></w:p>"#;
        assert_eq!(texts(body), ["a\t"]);
    }

    #[test]
    fn a_mark_without_content_does_not_end_the_change_around_it() {
        let paragraphs = parse_document(
            "<w:document><w:p><w:del><w:r><w:rPr><w:ins/></w:rPr><w:delText>a</w:delText></w:r></w:del></w:p></w:document>",
        )
        .unwrap();
        assert_eq!(paragraphs[0].segments[0].kind, TextSegmentKind::Deleted);
    }

    #[test]
    fn owned_text_reuses_the_input_buffer_for_a_new_segment() {
        let mut paragraph = ParagraphData::new(false, Vec::new(), false, false);
        let text = String::from("hello");
        let buffer = text.as_ptr();

        paragraph.add_owned_text(text, TextSegmentKind::Normal);

        assert_eq!(paragraph.segments[0].content, "hello");
        assert_eq!(paragraph.segments[0].content.as_ptr(), buffer);
    }

    #[test]
    fn owned_text_appends_to_an_adjacent_segment_of_the_same_kind() {
        let mut paragraph = ParagraphData::new(false, Vec::new(), false, false);
        paragraph.add_text("hello", TextSegmentKind::Normal);

        paragraph.add_owned_text(String::from(" world"), TextSegmentKind::Normal);

        assert_eq!(
            paragraph.segments,
            vec![TextSegment {
                kind: TextSegmentKind::Normal,
                content: String::from("hello world"),
            }]
        );
    }

    #[test]
    fn text_removes_carriage_returns_without_space_preserve() {
        let paragraphs = parse_document(
            "<w:document xmlns:w=\"w\"><w:body><w:p><w:r><w:t><![CDATA[a\rb]]></w:t></w:r></w:p></w:body></w:document>",
        )
        .unwrap();

        assert_eq!(paragraphs[0].segments[0].content, "ab");
    }

    #[test]
    fn text_keeps_carriage_returns_with_space_preserve() {
        let paragraphs = parse_document(
            "<w:document xmlns:w=\"w\"><w:body><w:p><w:r><w:t xml:space=\"preserve\"><![CDATA[a\rb]]></w:t></w:r></w:p></w:body></w:document>",
        )
        .unwrap();

        assert_eq!(paragraphs[0].segments[0].content, "a\rb");
    }
}
