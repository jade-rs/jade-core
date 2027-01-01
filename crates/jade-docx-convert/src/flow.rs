//! The flow model every converter reads into and writes out of: what a
//! document is when the format it came in no longer matters — sections of
//! paragraphs and tables, runs of formatted text, pictures with their bytes.
//!
//! Lengths are in twentieths of a point (twips), as Word's own settings and
//! RTF count them; picture sizes are in EMU (914 400 to the inch), as
//! DrawingML counts them.

/// A document: its sections, in order, and what describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowDocument {
    pub title: Option<String>,
    pub author: Option<String>,
    /// The face body text is set in, where the source names one.
    pub default_font: Option<String>,
    /// The body text size, in half-points.
    pub default_size: Option<u32>,
    /// The language body text is in, as a BCP 47 tag (`ja-JP`).
    pub language: Option<String>,
    pub sections: Vec<FlowSection>,
}

impl FlowDocument {
    /// A document of one section on the default page.
    pub fn single(blocks: Vec<Block>) -> Self {
        Self {
            sections: vec![FlowSection {
                blocks,
                ..FlowSection::default()
            }],
            ..Self::default()
        }
    }

    /// Every paragraph's text, a line each, tables cell by cell: what a
    /// test looks for.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for section in &self.sections {
            for block in &section.blocks {
                block.push_plain_text(&mut out);
            }
        }
        out
    }

    /// Every block of every section, in order.
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.sections
            .iter()
            .flat_map(|section| section.blocks.iter())
    }

    /// Every paragraph, tables and all, in reading order.
    pub fn paragraphs(&self) -> Vec<&Paragraph> {
        let mut out = Vec::new();
        for block in self.blocks() {
            block.collect_paragraphs(&mut out);
        }
        out
    }
}

/// A run of pages with one page setup, and its header and footer.
#[derive(Clone, Default, PartialEq)]
pub struct FlowSection {
    pub page: PageSetup,
    /// The writing direction of the section's body.
    pub text_direction: Option<TextDirection>,
    pub header: Vec<Block>,
    pub footer: Vec<Block>,
    pub blocks: Vec<Block>,
}

impl std::fmt::Debug for FlowSection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut section = formatter.debug_struct("FlowSection");
        section.field("page", &self.page);
        if let Some(direction) = self.text_direction {
            section.field("text_direction", &direction);
        }
        section
            .field("header", &self.header)
            .field("footer", &self.footer)
            .field("blocks", &self.blocks)
            .finish()
    }
}

/// A Word section's writing direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDirection {
    LrTb,
    TbRl,
    BtLr,
    LrTbV,
    TbRlV,
    BtLrV,
    TbLrV,
}

impl TextDirection {
    pub(crate) fn from_docx(value: &str) -> Option<Self> {
        Some(match value {
            "lrTb" => Self::LrTb,
            "tbRl" => Self::TbRl,
            "btLr" => Self::BtLr,
            "lrTbV" => Self::LrTbV,
            "tbRlV" => Self::TbRlV,
            "btLrV" => Self::BtLrV,
            "tbLrV" => Self::TbLrV,
            _ => return None,
        })
    }

    pub(crate) fn docx_value(self) -> &'static str {
        match self {
            Self::LrTb => "lrTb",
            Self::TbRl => "tbRl",
            Self::BtLr => "btLr",
            Self::LrTbV => "lrTbV",
            Self::TbRlV => "tbRlV",
            Self::BtLrV => "btLrV",
            Self::TbLrV => "tbLrV",
        }
    }
}

/// The paper and margins, in twips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageSetup {
    pub width: u32,
    pub height: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
    pub header: u32,
    pub footer: u32,
}

impl Default for PageSetup {
    /// A4 with Word's 25.4 mm margins.
    fn default() -> Self {
        Self {
            width: 11906,
            height: 16838,
            top: 1440,
            right: 1440,
            bottom: 1440,
            left: 1440,
            header: 720,
            footer: 720,
        }
    }
}

impl PageSetup {
    pub fn landscape(&self) -> bool {
        self.width > self.height
    }

    /// The width text runs across, between the margins.
    pub fn text_width(&self) -> u32 {
        self.body_width().max(720)
    }

    pub(crate) fn body_width(&self) -> u32 {
        self.width
            .saturating_sub(self.left)
            .saturating_sub(self.right)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

impl Block {
    fn push_plain_text(&self, out: &mut String) {
        match self {
            Block::Paragraph(paragraph) => {
                out.push_str(&paragraph.text());
                out.push('\n');
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        for block in &cell.blocks {
                            block.push_plain_text(out);
                        }
                    }
                }
            }
        }
    }

    fn collect_paragraphs<'a>(&'a self, out: &mut Vec<&'a Paragraph>) {
        match self {
            Block::Paragraph(paragraph) => out.push(paragraph),
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        for block in &cell.blocks {
                            block.collect_paragraphs(out);
                        }
                    }
                }
            }
        }
    }
}

/// What kind of paragraph it is, which the formats name differently: a
/// heading is `h2` in HTML, `text:h` in ODT, `heading 2` in Word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ParagraphKind {
    #[default]
    Normal,
    /// Heading 1–9.
    Heading(u8),
    Title,
    /// Preformatted text: a fixed-pitch face, spaces kept.
    Preformatted,
    Quote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Center,
    Right,
    Justify,
}

/// Line spacing: a multiple of single (240 = single), or an exact or
/// minimum height in twips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSpacing {
    Multiple(u32),
    Exact(u32),
    AtLeast(u32),
}

/// The left and first-line indents the written lists give `level`.
pub(crate) fn list_level_indents(level: u8) -> (i32, i32) {
    (720 + 720 * level.min(8) as i32, -360)
}

/// A paragraph in a list: bulleted or numbered, and how deep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub ordered: bool,
    /// 0 for the outermost level.
    pub level: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paragraph {
    pub kind: ParagraphKind,
    pub alignment: Option<Alignment>,
    /// Twips; the first line's is relative to the left indent, negative for
    /// a hanging indent.
    pub indent_left: i32,
    pub indent_right: i32,
    pub indent_first_line: i32,
    pub space_before: Option<u32>,
    pub space_after: Option<u32>,
    pub line_spacing: Option<LineSpacing>,
    pub list: Option<ListItem>,
    pub page_break_before: bool,
    pub keep_with_next: bool,
    /// The paragraph's background, `RRGGBB`.
    pub shading: Option<String>,
    pub inlines: Vec<Inline>,
}

impl Paragraph {
    pub fn with_text(text: &str) -> Self {
        Self {
            inlines: vec![Inline::Text(text.to_string(), CharFormat::default())],
            ..Self::default()
        }
    }

    /// The paragraph's text: tabs as tabs, breaks as newlines, pictures as
    /// nothing.
    pub fn text(&self) -> String {
        let mut out = String::new();
        inline_text(&self.inlines, &mut out);
        out
    }

    /// The last character of the plain-text view, without building the full string.
    #[cfg(feature = "pdf")]
    pub(crate) fn last_text_char(&self) -> Option<char> {
        fn last_char(inlines: &[Inline]) -> Option<char> {
            inlines.iter().rev().find_map(|inline| match inline {
                Inline::Text(text, _) => text.chars().next_back(),
                Inline::Tab => Some('\t'),
                Inline::LineBreak => Some('\n'),
                Inline::PageBreak => Some('\u{c}'),
                Inline::Image(_) => None,
                Inline::Ruby(ruby) => last_char(&ruby.base),
            })
        }
        last_char(&self.inlines)
    }

    /// Adds text in `format`, joined to the run before when that run is
    /// formatted the same.
    pub fn push_text(&mut self, text: &str, format: &CharFormat) {
        if text.is_empty() {
            return;
        }
        if let Some(Inline::Text(last, last_format)) = self.inlines.last_mut() {
            if last_format == format {
                last.push_str(text);
                return;
            }
        }
        self.inlines
            .push(Inline::Text(text.to_string(), format.clone()));
    }

    pub fn is_empty(&self) -> bool {
        self.inlines.is_empty()
    }

    /// The left and first-line indents a list paragraph is written with: its
    /// own, or else those of its level.
    pub fn list_indents(&self, level: (i32, i32)) -> (i32, i32) {
        let own = |own: i32, level: i32| if own == 0 { level } else { own };
        (
            own(self.indent_left, level.0),
            own(self.indent_first_line, level.1),
        )
    }

    /// The other way around: an indent that is the level's is not the
    /// paragraph's own.
    pub fn drop_list_indents(&mut self, level: (i32, i32)) {
        if self.indent_left == level.0 {
            self.indent_left = 0;
        }
        if self.indent_first_line == level.1 {
            self.indent_first_line = 0;
        }
    }

    /// Whether the written format must undo its heading style's keeping with
    /// the next paragraph.
    pub fn heading_lets_go(&self) -> bool {
        matches!(self.kind, ParagraphKind::Heading(_)) && !self.keep_with_next
    }

    /// For readers that resolve styles, where nothing said means the
    /// document's default: a heading or a title says so, or it would take
    /// the spacing and size the written format's own style has.
    pub fn spell_out_defaults(&mut self, default_size: u32) {
        fn sizes(inlines: &mut [Inline], size: u32) {
            for inline in inlines {
                match inline {
                    Inline::Text(_, format) => {
                        format.size.get_or_insert(size);
                    }
                    Inline::Ruby(ruby) => sizes(&mut ruby.base, size),
                    _ => {}
                }
            }
        }
        if matches!(self.kind, ParagraphKind::Heading(_) | ParagraphKind::Title) {
            self.space_before.get_or_insert(0);
            self.space_after.get_or_insert(0);
        }
        if !matches!(self.kind, ParagraphKind::Normal | ParagraphKind::Quote) {
            sizes(&mut self.inlines, default_size);
        }
    }
}

/// Whether a font, by its name, is a Japanese one: text in any script set in
/// it is meant to use it.
pub fn is_japanese_font(name: &str) -> bool {
    !name.is_ascii()
        || [
            "MS Mincho",
            "MS Gothic",
            "MS PMincho",
            "MS PGothic",
            "Meiryo",
            "Yu Mincho",
            "Yu Gothic",
        ]
        .contains(&name)
}

/// 240ths of a line as a percentage, to the hundredth: enough to read the
/// same number back.
pub(crate) fn line_percent(line: u32) -> f64 {
    (line as f64 / 2.4 * 100.0).round() / 100.0
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String, CharFormat),
    Ruby(Box<Ruby>),
    Tab,
    LineBreak,
    PageBreak,
    Image(Image),
}

impl Inline {
    pub fn link(&self) -> Option<&str> {
        match self {
            Self::Text(_, format) => format.link.as_deref(),
            Self::Ruby(ruby) => ruby.base.first().and_then(Self::link),
            _ => None,
        }
    }
}

/// A phonetic guide, with independently formatted base and reading runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ruby {
    pub base: Vec<Inline>,
    pub guide: Vec<Inline>,
    /// A Word ruby alignment token, such as `distributeSpace`.
    pub alignment: Option<String>,
    /// The guide size from the annotation's properties, in half-points.
    pub size: Option<u32>,
    /// The rise of the guide above the base, in half-points.
    pub raise: Option<u32>,
    /// The base size from the annotation's properties, in half-points.
    pub base_size: Option<u32>,
    pub language: Option<String>,
}

impl Ruby {
    pub fn base_text(&self) -> String {
        let mut text = String::new();
        inline_text(&self.base, &mut text);
        text
    }

    pub fn guide_text(&self) -> String {
        let mut text = String::new();
        inline_text(&self.guide, &mut text);
        text
    }

    /// Word's equivalent legacy EQ field for simple text operands.
    pub fn word_equation(&self) -> Option<String> {
        if !self
            .base
            .iter()
            .chain(&self.guide)
            .all(|inline| matches!(inline, Inline::Text(..)))
        {
            return None;
        }
        let base = self.base_text();
        let guide = self.guide_text();
        let suitable = |text: &str| {
            !text.is_empty()
                && !text
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\\' | '(' | ')' | ',' | '"' | ';'))
        };
        if !suitable(&base) || !suitable(&guide) {
            return None;
        }
        let (alignment, overstrike) = match self.alignment.as_deref() {
            Some("distributeLetter") => (1, 'd'),
            Some("distributeSpace") => (2, 'd'),
            Some("left") => (3, 'l'),
            Some("right") => (4, 'r'),
            _ => (0, 'c'),
        };
        let size = self
            .size
            .or_else(|| {
                self.guide.iter().find_map(|inline| {
                    if let Inline::Text(_, format) = inline {
                        format.size
                    } else {
                        None
                    }
                })
            })
            .unwrap_or(10);
        let raise = self.raise.unwrap_or(20) / 2;
        Some(format!(
            r" EQ \* jc{alignment} \* hps{size} \o\a{overstrike}(\s\up{raise}({guide}),{base}) "
        ))
    }
}

fn inline_text(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text, _) => out.push_str(text),
            Inline::Ruby(ruby) => inline_text(&ruby.base, out),
            Inline::Tab => out.push('\t'),
            Inline::LineBreak => out.push('\n'),
            Inline::PageBreak => out.push('\u{c}'),
            Inline::Image(_) => {}
        }
    }
}

/// A run's character formatting. `None` and `false` are what the paragraph
/// gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub small_caps: bool,
    pub all_caps: bool,
    /// Hidden text (`w:vanish`).
    pub hidden: bool,
    /// Half-points.
    pub size: Option<u32>,
    /// The Latin face.
    pub font: Option<String>,
    /// The East Asian face, where it differs.
    pub east_asian_font: Option<String>,
    /// `RRGGBB`.
    pub color: Option<String>,
    /// One of Word's highlight names (`yellow`, `green`, …).
    pub highlight: Option<String>,
    /// A background colour that is not a highlight, `RRGGBB`.
    pub shading: Option<String>,
    /// The hyperlink the run belongs to: a URL, or `#bookmark`.
    pub link: Option<String>,
}

impl CharFormat {
    pub fn is_plain(&self) -> bool {
        *self == CharFormat::default()
    }
}

/// A picture, with its stored bytes shared by copies of the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub data: std::sync::Arc<Vec<u8>>,
    pub format: ImageFormat,
    /// The picture size before applying its transform, in EMU.
    pub width: u64,
    pub height: u64,
    pub transform: ImageTransform,
    pub crop: ImageCrop,
    /// Alternative text.
    pub description: Option<String>,
}

/// Insets from the bitmap edges in thousandths of a percent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageCrop {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageTransform {
    /// Clockwise rotation in DrawingML units of 1/60,000 degree.
    pub rotation: i32,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

impl ImageTransform {
    fn bounding_width(self, width: u64, height: u64) -> u64 {
        match self.rotation.rem_euclid(180 * 60_000) {
            0 => width,
            5_400_000 => height,
            rotation => {
                let angle = (f64::from(rotation) / 60_000.0).to_radians();
                let (sin, cos) = angle.sin_cos();
                (cos.abs() * width as f64 + sin.abs() * height as f64).ceil() as u64
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Tiff,
    Emf,
    Wmf,
}

impl ImageFormat {
    /// What the bytes are, read from their signature.
    pub fn sniff(data: &[u8]) -> Option<Self> {
        if data.starts_with(b"\x89PNG") {
            Some(Self::Png)
        } else if data.starts_with(&[0xff, 0xd8]) {
            Some(Self::Jpeg)
        } else if data.starts_with(b"GIF8") {
            Some(Self::Gif)
        } else if data.starts_with(b"BM") {
            Some(Self::Bmp)
        } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
            Some(Self::Tiff)
        } else if data.len() > 44 && data[0..4] == [1, 0, 0, 0] && &data[40..44] == b" EMF" {
            Some(Self::Emf)
        } else if data.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]) || data.starts_with(&[1, 0, 9, 0]) {
            Some(Self::Wmf)
        } else {
            None
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Emf => "emf",
            Self::Wmf => "wmf",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Tiff => "image/tiff",
            Self::Emf => "image/x-emf",
            Self::Wmf => "image/x-wmf",
        }
    }

    /// The size a picture's own header gives, in pixels, where it is one
    /// the header can be read from cheaply.
    pub fn pixel_size(data: &[u8]) -> Option<(u32, u32)> {
        match Self::sniff(data)? {
            Self::Png if data.len() >= 24 => Some((
                u32::from_be_bytes(data[16..20].try_into().ok()?),
                u32::from_be_bytes(data[20..24].try_into().ok()?),
            )),
            Self::Gif if data.len() >= 10 => Some((
                u16::from_le_bytes([data[6], data[7]]) as u32,
                u16::from_le_bytes([data[8], data[9]]) as u32,
            )),
            Self::Bmp if data.len() >= 26 => Some((
                i32::from_le_bytes(data[18..22].try_into().ok()?).unsigned_abs(),
                i32::from_le_bytes(data[22..26].try_into().ok()?).unsigned_abs(),
            )),
            Self::Jpeg => jpeg_size(data),
            _ => None,
        }
    }
}

fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    while at + 9 < data.len() {
        if data[at] != 0xff {
            at += 1;
            continue;
        }
        let marker = data[at + 1];
        if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            at += 2;
            continue;
        }
        let length = u16::from_be_bytes([data[at + 2], data[at + 3]]) as usize;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let height = u16::from_be_bytes([data[at + 5], data[at + 6]]) as u32;
            let width = u16::from_be_bytes([data[at + 7], data[at + 8]]) as u32;
            return Some((width, height));
        }
        at += 2 + length;
    }
    None
}

/// EMU per pixel at 96 to the inch.
pub const EMU_PER_PIXEL: u64 = 9525;
/// EMU per twip.
pub const EMU_PER_TWIP: u64 = 635;

impl Image {
    /// A picture at its own pixel size (96 to the inch), or an inch square
    /// when the header does not say.
    pub fn new(data: Vec<u8>, description: Option<String>) -> Option<Self> {
        let format = ImageFormat::sniff(&data)?;
        let (width, height) = ImageFormat::pixel_size(&data).unwrap_or((96, 96));
        Some(Self {
            data: std::sync::Arc::new(data),
            format,
            width: width.max(1) as u64 * EMU_PER_PIXEL,
            height: height.max(1) as u64 * EMU_PER_PIXEL,
            transform: ImageTransform::default(),
            crop: ImageCrop::default(),
            description,
        })
    }

    /// Shrinks the picture, keeping its proportions, to no wider than
    /// `width` EMU.
    pub fn fit_width(&mut self, width: u64) {
        (self.width, self.height) = self.fitted_size(width);
    }

    pub(crate) fn fitted_size(&self, width: u64) -> (u64, u64) {
        let displayed_width = self.transform.bounding_width(self.width, self.height);
        if displayed_width > width {
            scaled_picture_size((self.width, self.height), displayed_width, width)
        } else {
            (self.width, self.height)
        }
    }

    /// Leaves room for both the inline extent and the rotated picture. Check
    /// the size the DOCX writer will use after its own width limit.
    #[cfg(feature = "pdf")]
    pub(crate) fn fitted_page_size(&self, page_width: u64, page_height: u64) -> Option<(u64, u64)> {
        let (width, height) = self.fitted_size(page_width);
        let display_height = self.transform.bounding_width(height, width).max(height);
        (display_height > page_height)
            .then(|| scaled_picture_size((width, height), display_height, page_height))
    }
}

fn scaled_picture_size((width, height): (u64, u64), extent: u64, limit: u64) -> (u64, u64) {
    let scale = |axis| (u128::from(axis) * u128::from(limit) / u128::from(extent)) as u64;
    (scale(width), scale(height))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// Each grid column's width, twips.
    pub columns: Vec<u32>,
    pub rows: Vec<Row>,
    /// Whether the cells are ruled, as a grid.
    pub borders: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Repeats at the top of each page.
    pub header: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub blocks: Vec<Block>,
    /// How many grid columns the cell spans.
    pub span: u32,
    pub vertical_merge: VerticalMerge,
    /// `RRGGBB`.
    pub shading: Option<String>,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            span: 1,
            vertical_merge: VerticalMerge::None,
            shading: None,
        }
    }
}

impl Cell {
    pub fn with_text(text: &str) -> Self {
        Self {
            blocks: vec![Block::Paragraph(Paragraph::with_text(text))],
            ..Self::default()
        }
    }
}

/// A cell merged with the ones below it: the first starts the merge, the
/// rest continue it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerticalMerge {
    #[default]
    None,
    Restart,
    Continue,
}

impl Table {
    /// Columns of equal width across `width` twips, for a source that does
    /// not say how wide they are.
    pub fn even_columns(count: usize, width: u32) -> Vec<u32> {
        let count = count.max(1) as u32;
        vec![width / count; count as usize]
    }

    /// How many grid columns the widest row spans.
    pub fn grid_width(&self) -> usize {
        self.rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.span.max(1) as usize).sum())
            .max()
            .unwrap_or(0)
    }
}

/// The highlight colours Word knows, by name and colour.
pub const HIGHLIGHTS: &[(&str, &str)] = &[
    ("yellow", "FFFF00"),
    ("green", "00FF00"),
    ("cyan", "00FFFF"),
    ("magenta", "FF00FF"),
    ("blue", "0000FF"),
    ("red", "FF0000"),
    ("darkBlue", "000080"),
    ("darkCyan", "008080"),
    ("darkGreen", "008000"),
    ("darkMagenta", "800080"),
    ("darkRed", "800000"),
    ("darkYellow", "808000"),
    ("darkGray", "808080"),
    ("lightGray", "C0C0C0"),
    ("black", "000000"),
    ("white", "FFFFFF"),
];

/// The colour of a highlight name.
pub fn highlight_color(name: &str) -> Option<&'static str> {
    HIGHLIGHTS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, color)| *color)
}

/// The highlight whose colour is `color`, if there is one.
pub fn highlight_named(color: &str) -> Option<&'static str> {
    let color = color.trim_start_matches('#');
    HIGHLIGHTS
        .iter()
        .find(|(_, known)| known.eq_ignore_ascii_case(color))
        .map(|(name, _)| *name)
}
