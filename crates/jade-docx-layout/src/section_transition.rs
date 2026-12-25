// The reader's setting: the document core shares this file without the layout engine.
use jade_docx_reader::word_platform::{word_layout_platform, WordLayoutPlatform};

/// Default page geometry used when section settings omit an attribute.
pub const DEFAULT_PAGE_WIDTH_PT: f32 = 595.0;
pub const DEFAULT_PAGE_HEIGHT_PT: f32 = 842.0;
pub const DEFAULT_MARGIN_PT: f32 = 72.0;

/// Word uses the same section direction for tbRlV and tbLrV (MS-OE376 §2.1.590).
pub fn word_section_text_direction(
    direction: jade_docx_reader::document::TextDirection,
) -> jade_docx_reader::document::TextDirection {
    use jade_docx_reader::document::TextDirection;
    match direction {
        TextDirection::TbRlV => TextDirection::TbLrV,
        direction => direction,
    }
}

/// Word section break behavior from `w:sectPr/w:type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionBreakType {
    Continuous,
    NextColumn,
    NextPage,
    EvenPage,
    OddPage,
}

/// Layout action at a Word section boundary.
///
/// This is intentionally independent of renderer coordinates and canvas state:
/// `jade-docx-layout` decides *which flow container comes next*, while the renderer
/// only materializes that decision using its current page and column geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionTransition {
    /// Continue at the current vertical position. Used by a same-geometry
    /// `continuous` section break.
    Stay,
    /// Restart at the top of the next column on the current page.
    NextColumn,
    /// Advance one or more physical pages, restarting in column one. Values
    /// greater than one represent Word's inserted odd/even parity page.
    NextPage { page_advances: usize },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPageMargins {
    pub left: f32,
    pub right: f32,
    pub top: f32,
}

/// Resolves Word's logical facing-page margins into physical page edges.
pub fn resolve_page_margins(
    margin_left_pt: f32,
    margin_right_pt: f32,
    margin_top_pt: f32,
    gutter_pt: f32,
    gutter_at_top: bool,
    mirror_margins: bool,
    page_number: usize,
) -> ResolvedPageMargins {
    let (mut left, top) =
        apply_page_gutter(margin_left_pt, margin_top_pt, gutter_pt, gutter_at_top);
    let mut right = margin_right_pt;
    if mirror_margins && page_number.is_multiple_of(2) {
        std::mem::swap(&mut left, &mut right);
    }
    ResolvedPageMargins { left, right, top }
}

/// The page a sheet carries when it is printed two pages to a sheet
/// (`w:printTwoOnOne`, Word's 袋とじ) or folded into a booklet
/// (`w:bookFoldPrinting`, 本 (縦方向に谷折り)): half the sheet. A book fold
/// halves the long side, the way the sheet folds; two pages to a sheet halve
/// the sheet along its longer side too, so an upright sheet carries two pages
/// one above the other.
/// Word for Mac 16.118 takes `w:pgSz` as the page itself, one half of the
/// sheet, when it prints two pages to a sheet.
pub fn folded_page_size(
    width_pt: f32,
    height_pt: f32,
    print_two_on_one: bool,
    book_fold: bool,
) -> (f32, f32) {
    if book_fold {
        let (short, long) = (width_pt.min(height_pt), width_pt.max(height_pt));
        return (long / 2.0, short);
    }
    if print_two_on_one
        && jade_docx_reader::word_platform::word_layout_platform()
            != jade_docx_reader::word_platform::WordLayoutPlatform::Mac
    {
        return if width_pt > height_pt {
            (width_pt / 2.0, height_pt)
        } else {
            (width_pt, height_pt / 2.0)
        };
    }
    (width_pt, height_pt)
}

/// Applies a section gutter to the edge selected by `w:gutterAtTop`.
pub fn apply_page_gutter(
    margin_left_pt: f32,
    margin_top_pt: f32,
    gutter_pt: f32,
    gutter_at_top: bool,
) -> (f32, f32) {
    if gutter_at_top {
        (margin_left_pt, margin_top_pt + gutter_pt)
    } else {
        (margin_left_pt + gutter_pt, margin_top_pt)
    }
}

impl SectionBreakType {
    pub fn from_word_value(value: Option<&str>) -> Self {
        match value {
            Some("continuous") => Self::Continuous,
            Some("nextColumn") => Self::NextColumn,
            Some("evenPage") => Self::EvenPage,
            Some("oddPage") => Self::OddPage,
            // ECMA-376 defaults an omitted or unknown section type to nextPage.
            Some("nextPage") | None | Some(_) => Self::NextPage,
        }
    }

    /// The break a section's `w:type` makes in `document`.
    ///
    /// Word for Windows honors `nextColumn` only in its legacy layouts. A
    /// document that declares compatibility mode 15 or later starts such a
    /// section on a new page, whatever columns the page has left; one that
    /// declares an earlier mode, or none, continues in the next column.
    pub fn for_document(value: Option<&str>, document: &jade_docx_reader::Document) -> Self {
        Self::from_word_value(value).in_windows_compatibility_mode(
            (jade_docx_reader::word_platform::word_layout_platform()
                == jade_docx_reader::word_platform::WordLayoutPlatform::Windows)
                .then(|| document.compat.setting("compatibilityMode")?.parse().ok())
                .flatten(),
        )
    }

    /// See [`Self::for_document`]: `mode` is the compatibility mode a
    /// document laid out as Word for Windows declares.
    pub fn in_windows_compatibility_mode(self, mode: Option<u32>) -> Self {
        match self {
            Self::NextColumn if mode.is_some_and(|mode| mode >= 15) => Self::NextPage,
            other => other,
        }
    }

    /// A visible terminal manual break advances continuous and next-column
    /// sections to column one of the next page.
    pub fn after_manual_page_break(self) -> Self {
        match self {
            Self::Continuous | Self::NextColumn => Self::NextPage,
            other => other,
        }
    }
}

/// Resolve the next flow container before laying out a section.
///
/// `current_page` is the one-based number the page before the break
/// displays; Word settles oddPage/evenPage parity by displayed numbers, not
/// physical positions. A section that restarts its numbering
/// (`w:pgNumType w:start`) settles that parity with
/// [`parity_page_advances`] instead. `has_next_column` describes the section being
/// left, because its final column determines whether `nextColumn` can remain on
/// the current physical page. A page-geometry change wins over a column break:
/// Word cannot apply two page sizes or margin boxes to one physical page.
pub fn resolve_section_transition(
    section_type: SectionBreakType,
    current_page: usize,
    page_geometry_changed: bool,
    has_next_column: bool,
) -> SectionTransition {
    match section_type {
        SectionBreakType::Continuous if !page_geometry_changed => SectionTransition::Stay,
        SectionBreakType::NextColumn if !page_geometry_changed && has_next_column => {
            SectionTransition::NextColumn
        }
        SectionBreakType::Continuous
        | SectionBreakType::NextColumn
        | SectionBreakType::NextPage => SectionTransition::NextPage { page_advances: 1 },
        SectionBreakType::OddPage | SectionBreakType::EvenPage => SectionTransition::NextPage {
            page_advances: parity_page_advances(section_type, current_page, None, false),
        },
    }
}

/// Pages an oddPage/evenPage break advances: 2 when Word inserts a blank
/// page first. `previous_number` is the number the page before the break
/// displays, and `restart` the incoming section's `w:pgNumType w:start`.
///
/// An odd-numbered page is a right-hand page, so the numbers on either
/// side of the break must differ in parity. A section that continues the
/// numbering needs a blank when the next number lacks the break's parity;
/// one that restarts needs a blank when its start shares the previous
/// page's parity. Other break types advance one page.
///
/// Word for Windows inserts that blank before a restarting section only in a
/// document with facing pages (`w:evenAndOddHeaders` or `w:mirrorMargins`):
/// otherwise the section starts on the very next page, whatever its number.
pub fn parity_page_advances(
    section_type: SectionBreakType,
    previous_number: usize,
    restart: Option<usize>,
    facing_pages: bool,
) -> usize {
    let blank = match (section_type, restart) {
        (SectionBreakType::OddPage | SectionBreakType::EvenPage, Some(start)) => {
            previous_number % 2 == section_start_number(section_type, start) % 2
                && (facing_pages || word_layout_platform() == WordLayoutPlatform::Mac)
        }
        (SectionBreakType::OddPage, None) => previous_number.saturating_add(1).is_multiple_of(2),
        (SectionBreakType::EvenPage, None) => !previous_number.saturating_add(1).is_multiple_of(2),
        _ => false,
    };
    if blank {
        2
    } else {
        1
    }
}

/// The number the first page of a section restarting at `start` shows. Word
/// for Windows raises a start of the wrong parity by one: an evenPage section
/// starting at 7 shows 8.
pub fn section_start_number(section_type: SectionBreakType, start: usize) -> usize {
    let raised = word_layout_platform() == WordLayoutPlatform::Windows
        && match section_type {
            SectionBreakType::OddPage => start.is_multiple_of(2),
            SectionBreakType::EvenPage => !start.is_multiple_of(2),
            _ => false,
        };
    start + usize::from(raised)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jade_docx_reader::word_platform::set_word_layout_platform;

    #[test]
    fn a_folded_sheet_carries_half_pages() {
        // A4 landscape folded into a booklet: A5 upright pages.
        assert_eq!(folded_page_size(842.0, 595.0, false, true), (421.0, 595.0));
        // A4 upright, two pages to a sheet: two A5 landscape halves.
        assert_eq!(folded_page_size(595.0, 842.0, true, false), (595.0, 421.0));
        assert_eq!(folded_page_size(595.0, 842.0, false, false), (595.0, 842.0));
        // Word for Mac 16.118 sets `w:pgSz` as one of the two pages.
        set_word_layout_platform(WordLayoutPlatform::Mac);
        assert_eq!(folded_page_size(595.0, 842.0, true, false), (595.0, 842.0));
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }

    #[test]
    fn a_restarting_section_needs_a_blank_when_its_start_shares_the_previous_parity() {
        use SectionBreakType::{EvenPage, OddPage};
        set_word_layout_platform(WordLayoutPlatform::Mac);
        // Front matter on page 1, then chapter 1 restarting at 1.
        assert_eq!(parity_page_advances(OddPage, 1, Some(1), false), 2);
        assert_eq!(parity_page_advances(OddPage, 1, Some(2), false), 1);
        assert_eq!(parity_page_advances(EvenPage, 2, Some(2), false), 2);
        assert_eq!(parity_page_advances(EvenPage, 1, Some(2), false), 1);
        assert_eq!(section_start_number(EvenPage, 7), 7);
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            // Continuing numbers keep the break's parity.
            assert_eq!(parity_page_advances(OddPage, 2, None, false), 1);
            assert_eq!(parity_page_advances(OddPage, 1, None, false), 2);
            assert_eq!(parity_page_advances(EvenPage, 1, None, false), 1);
            assert_eq!(parity_page_advances(EvenPage, 2, None, false), 2);
            assert_eq!(
                parity_page_advances(SectionBreakType::NextPage, 1, Some(1), false),
                1
            );
        }
    }

    #[test]
    fn windows_raises_a_restart_of_the_wrong_parity_and_needs_facing_pages_for_a_blank() {
        use SectionBreakType::{EvenPage, NextPage, OddPage};
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for (kind, start, shown) in [
            (EvenPage, 7, 8),
            (EvenPage, 8, 8),
            (OddPage, 7, 7),
            (OddPage, 8, 9),
            (NextPage, 7, 7),
        ] {
            assert_eq!(section_start_number(kind, start), shown);
        }
        // Pages shown before the break, and the pages Word advances with and
        // without facing pages.
        for (kind, previous, start, facing) in [
            (EvenPage, 1, 7, 1),
            (EvenPage, 2, 7, 2),
            (EvenPage, 3, 8, 1),
            (OddPage, 1, 8, 2),
            (OddPage, 2, 8, 1),
            (OddPage, 3, 7, 2),
        ] {
            assert_eq!(
                parity_page_advances(kind, previous, Some(start), true),
                facing
            );
            assert_eq!(parity_page_advances(kind, previous, Some(start), false), 1);
        }
    }

    #[test]
    fn omitted_section_type_defaults_to_next_page() {
        assert_eq!(
            SectionBreakType::from_word_value(None),
            SectionBreakType::NextPage
        );
        assert_eq!(
            resolve_section_transition(SectionBreakType::from_word_value(None), 1, false, false),
            SectionTransition::NextPage { page_advances: 1 }
        );
    }

    #[test]
    fn continuous_only_advances_when_page_geometry_changes() {
        assert_eq!(
            resolve_section_transition(SectionBreakType::Continuous, 1, false, true),
            SectionTransition::Stay
        );
        assert_eq!(
            resolve_section_transition(SectionBreakType::Continuous, 1, true, true),
            SectionTransition::NextPage { page_advances: 1 }
        );
    }

    #[test]
    fn next_column_uses_the_remaining_column_then_rolls_to_a_page() {
        // Section content ending in column one of a two-column page continues
        // at the top of column two without manufacturing a page break.
        assert_eq!(
            resolve_section_transition(SectionBreakType::NextColumn, 1, false, true),
            SectionTransition::NextColumn
        );

        // The same break at the last column has no on-page container left, so
        // Word advances to column one of the following page.
        assert_eq!(
            resolve_section_transition(SectionBreakType::NextColumn, 1, false, false),
            SectionTransition::NextPage { page_advances: 1 }
        );
    }

    #[test]
    fn windows_next_column_starts_a_page_from_compatibility_mode_15() {
        // Word 16.0.19127.20936: ten lines in column one of two, then a
        // nextColumn section. Modes 11, 12 and 14 and a document without a
        // mode continue in column two; mode 15 starts page 2.
        use SectionBreakType::{Continuous, NextColumn, NextPage};
        for mode in [None, Some(11), Some(12), Some(14)] {
            assert_eq!(NextColumn.in_windows_compatibility_mode(mode), NextColumn);
        }
        assert_eq!(NextColumn.in_windows_compatibility_mode(Some(15)), NextPage);
        assert_eq!(
            Continuous.in_windows_compatibility_mode(Some(15)),
            Continuous
        );
    }

    #[test]
    fn next_column_with_new_page_geometry_starts_a_new_page() {
        // Even if an old-layout column remains, the next section's page box
        // cannot begin midway through the current physical page.
        assert_eq!(
            resolve_section_transition(SectionBreakType::NextColumn, 1, true, true),
            SectionTransition::NextPage { page_advances: 1 }
        );
    }

    #[test]
    fn odd_and_even_breaks_insert_a_parity_page_when_needed() {
        assert_eq!(
            resolve_section_transition(SectionBreakType::OddPage, 1, false, false),
            SectionTransition::NextPage { page_advances: 2 }
        );
        assert_eq!(
            resolve_section_transition(SectionBreakType::OddPage, 2, false, false),
            SectionTransition::NextPage { page_advances: 1 }
        );
        assert_eq!(
            resolve_section_transition(SectionBreakType::EvenPage, 1, false, false),
            SectionTransition::NextPage { page_advances: 1 }
        );
        assert_eq!(
            resolve_section_transition(SectionBreakType::EvenPage, 2, false, false),
            SectionTransition::NextPage { page_advances: 2 }
        );
    }

    #[test]
    fn page_gutter_uses_top_edge_when_gutter_at_top_is_enabled() {
        assert_eq!(apply_page_gutter(72.0, 72.0, 18.0, false), (90.0, 72.0));
        assert_eq!(apply_page_gutter(72.0, 72.0, 18.0, true), (72.0, 90.0));
    }

    #[test]
    fn mirrored_page_margins_put_the_gutter_on_the_inside_edge() {
        let odd = resolve_page_margins(72.0, 54.0, 72.0, 18.0, false, true, 1);
        assert_eq!((odd.left, odd.right, odd.top), (90.0, 54.0, 72.0));

        let even = resolve_page_margins(72.0, 54.0, 72.0, 18.0, false, true, 2);
        assert_eq!((even.left, even.right, even.top), (54.0, 90.0, 72.0));

        let top_bound_even = resolve_page_margins(72.0, 54.0, 72.0, 18.0, true, true, 2);
        assert_eq!(
            (
                top_bound_even.left,
                top_bound_even.right,
                top_bound_even.top
            ),
            (54.0, 72.0, 90.0)
        );
    }
}
