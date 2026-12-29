//! The height Word for Windows gives the columns of a section it balances:
//! the smallest one whose columns hold the content when they are filled in
//! order under the ordinary rules: widow control, `w:keepLines`, `w:keepNext`
//! and rows that split, stay whole or repeat as headers.

use super::table::BalanceTable;
use jade_docx_layout::line_metrics::{resolve_widow_orphan_decision, WidowOrphanDecision};
use jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX;

/// How close the search comes to the smallest height, in px.
const PRECISION_PX: f64 = 0.02;

/// What one element takes up, measured in a single endless column.
pub(super) enum BalanceItem {
    Paragraph(BalanceParagraph),
    Table(BalanceTable),
}

#[derive(Default)]
pub(super) struct BalanceParagraph {
    /// Space above the first line that the paragraph before does not hold.
    pub(super) before: f64,
    /// Space below the last line.
    pub(super) after: f64,
    /// Each line's top and bottom, from the top of the first.
    pub(super) lines: Vec<(f64, f64)>,
    pub(super) widow_control: bool,
    pub(super) keep_lines: bool,
    pub(super) keep_next: bool,
}

/// Collects the items while the elements are measured.
#[derive(Default)]
pub(super) struct BalanceLog {
    /// The current element's lines: top and height, in page coordinates.
    pub(super) lines: Vec<(f64, f64)>,
    /// The current element, when it is a table.
    pub(super) table: Option<BalanceTable>,
    pub(super) items: Vec<BalanceItem>,
}

impl BalanceLog {
    /// Ends an element that took the flow from `start` to `end`.
    pub(super) fn finish_element(&mut self, start: f64, end: f64, rules: BalanceParagraph) {
        let lines = std::mem::take(&mut self.lines);
        if let Some(table) = self.table.take() {
            self.items.push(BalanceItem::Table(table));
            return;
        }
        let top = lines.first().map_or(start, |&(top, _)| top);
        let mut lines: Vec<_> = lines
            .iter()
            .map(|&(y, height)| (y - top, y - top + height))
            .collect();
        if lines.is_empty() && end > start {
            lines.push((0.0, end - start));
        }
        let bottom = lines.last().map_or(0.0, |&(_, bottom)| bottom);
        self.items.push(BalanceItem::Paragraph(BalanceParagraph {
            before: top - start,
            after: end - top - bottom,
            lines,
            ..rules
        }));
    }
}

impl BalanceParagraph {
    fn height(&self) -> f64 {
        self.lines.last().map_or(0.0, |&(_, bottom)| bottom)
    }

    /// The height of the lines that cannot part from the element above.
    fn head(&self) -> f64 {
        let count = self.lines.len();
        let head = if self.keep_lines || self.widow_control && count < 4 {
            count
        } else if self.widow_control {
            2
        } else {
            1
        };
        self.lines[..head.min(count)]
            .last()
            .map_or(0.0, |&(_, bottom)| bottom)
    }
}

/// Columns being filled up to one height.
pub(super) struct ColumnFill {
    pub(super) height: f64,
    /// The height of a column that is not balanced. What it cannot hold in
    /// one piece does not stay together.
    pub(super) full_height: f64,
    columns: usize,
    column: usize,
    pub(super) y: f64,
}

impl ColumnFill {
    pub(super) fn room(&self) -> f64 {
        self.height - self.y + FLOW_EPSILON_PX
    }

    /// Goes on to the next column, unless this is the last.
    pub(super) fn advance(&mut self) -> Option<()> {
        self.column += 1;
        self.y = 0.0;
        (self.column < self.columns).then_some(())
    }

    fn place_paragraph(&mut self, paragraph: &BalanceParagraph) -> Option<()> {
        let mut before = paragraph.before;
        let mut first = 0;
        while first < paragraph.lines.len() {
            let origin = paragraph.lines[first].0;
            let lines = &paragraph.lines[first..];
            let room = self.room() - before;
            let mut fit = lines
                .iter()
                .take_while(|line| line.1 - origin <= room)
                .count();
            let at_top = self.y == 0.0;
            if fit < lines.len() {
                if paragraph.keep_lines && first == 0 && paragraph.height() <= self.full_height {
                    fit = 0;
                } else if paragraph.widow_control {
                    fit = match resolve_widow_orphan_decision(lines.len(), fit) {
                        WidowOrphanDecision::MoveWholeParagraph => 0,
                        WidowOrphanDecision::BreakBeforeLine(line) => line,
                        WidowOrphanDecision::FlowNormally => fit,
                    };
                }
                if fit == 0 && at_top {
                    return None;
                }
                self.advance()?;
                if fit > 0 {
                    first += fit;
                    before = 0.0;
                }
                continue;
            }
            self.y += before + paragraph.height() - origin;
            break;
        }
        self.y += paragraph.after;
        Some(())
    }
}

/// Whether `columns` columns of `height` hold the items below what the first
/// one already has.
fn columns_hold(
    items: &[BalanceItem],
    used: f64,
    columns: usize,
    height: f64,
    full_height: f64,
) -> bool {
    let mut fill = ColumnFill {
        height,
        full_height,
        columns,
        column: 0,
        y: used,
    };
    let mut in_chain = false;
    items
        .iter()
        .enumerate()
        .try_for_each(|(index, item)| match item {
            BalanceItem::Paragraph(paragraph) => {
                if paragraph.keep_next && !in_chain {
                    let needed = chain_height(&items[index..]);
                    if needed > fill.room() && needed <= full_height {
                        // A chain makes the columns as tall as it is.
                        if fill.y == 0.0 {
                            return None;
                        }
                        fill.advance()?;
                        if needed > fill.room() {
                            return None;
                        }
                    }
                }
                in_chain = paragraph.keep_next;
                fill.place_paragraph(paragraph)
            }
            BalanceItem::Table(table) => {
                in_chain = false;
                table.fill(&mut fill)
            }
        })
        .is_some()
}

/// The height of paragraphs kept with the next, up to the opening lines of
/// the element after them.
fn chain_height(items: &[BalanceItem]) -> f64 {
    let mut height = 0.0;
    for item in items {
        match item {
            BalanceItem::Paragraph(paragraph) if paragraph.keep_next => {
                height += paragraph.before + paragraph.height() + paragraph.after;
            }
            BalanceItem::Paragraph(paragraph) => {
                return height + paragraph.before + paragraph.head()
            }
            BalanceItem::Table(table) => return height + table.first_row_height(),
        }
    }
    height
}

/// The smallest column height that holds the items, `None` when the columns
/// cannot hold them at their full height `room`.
pub(super) fn balanced_height(
    items: &[BalanceItem],
    used: f64,
    columns: usize,
    room: f64,
) -> Option<f64> {
    if !columns_hold(items, used, columns, room, room) {
        return None;
    }
    let (mut low, mut high) = (0.0, room);
    while high - low > PRECISION_PX {
        let middle = (low + high) / 2.0;
        if columns_hold(items, used, columns, middle, room) {
            high = middle;
        } else {
            low = middle;
        }
    }
    // The search allows the slack the flow does not always have.
    Some(high + FLOW_EPSILON_PX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(lines: usize) -> BalanceParagraph {
        BalanceParagraph {
            lines: (0..lines)
                .map(|line| (line as f64 * 10.0, (line + 1) as f64 * 10.0))
                .collect(),
            widow_control: true,
            ..Default::default()
        }
    }

    fn height(paragraphs: Vec<BalanceParagraph>, columns: usize) -> f64 {
        let items: Vec<_> = paragraphs.into_iter().map(BalanceItem::Paragraph).collect();
        balanced_height(&items, 0.0, columns, 1000.0)
            .expect("fits")
            .round()
    }

    #[test]
    fn plain_lines_are_shared_out_evenly() {
        assert_eq!(height(vec![paragraph(6), paragraph(6)], 2), 60.0);
        assert_eq!(height(vec![paragraph(9)], 2), 50.0);
        assert_eq!(height(vec![paragraph(9)], 3), 30.0);
    }

    #[test]
    fn widow_control_moves_or_keeps_lines_together() {
        // Three two-line paragraphs cannot be parted inside the second one.
        assert_eq!(height((0..3).map(|_| paragraph(2)).collect(), 2), 40.0);
        let loose = || BalanceParagraph {
            widow_control: false,
            ..paragraph(2)
        };
        assert_eq!(height((0..3).map(|_| loose()).collect(), 2), 30.0);
    }

    #[test]
    fn kept_lines_and_chains_stay_whole() {
        let kept = |lines| BalanceParagraph {
            keep_lines: true,
            ..paragraph(lines)
        };
        assert_eq!(height(vec![kept(8), paragraph(2)], 2), 80.0);
        let chained = |lines| BalanceParagraph {
            keep_next: true,
            ..paragraph(lines)
        };
        assert_eq!(height(vec![chained(4), chained(4), paragraph(6)], 2), 100.0);
    }

    #[test]
    fn space_before_counts_at_a_column_top_and_space_after_past_the_foot() {
        let spaced = |before, after| BalanceParagraph {
            before,
            after,
            ..paragraph(1)
        };
        assert_eq!(height((0..5).map(|_| spaced(20.0, 0.0)).collect(), 2), 90.0);
        assert_eq!(height((0..5).map(|_| spaced(0.0, 20.0)).collect(), 2), 70.0);
    }

    #[test]
    fn content_past_the_room_is_not_balanced() {
        let items = [BalanceItem::Paragraph(paragraph(30))];
        assert!(balanced_height(&items, 0.0, 2, 100.0).is_none());
        assert!(balanced_height(&items, 0.0, 3, 100.0).is_some());
    }
}
