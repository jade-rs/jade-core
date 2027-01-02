//! Which laid-out line a caret is on, and where on a line it can be.
//!
//! The offset that ends a wrapped line also starts the next one, so a caret
//! is an offset and the line it takes there ([`CaretAffinity`]). Drawing the
//! caret, the keys and hit testing all resolve lines here.

use super::{
    caret_x_for_line, CaretAffinity, LayoutOffset, LayoutPosition, LineLayout, SelectionManager,
    TextPosition, SOFT_BREAK_MIN_HIT_WIDTH,
};
use jade_docx_reader::document::{COLUMN_BREAK_STR, PAGE_BREAK_STR};
use std::ops::Range;

/// A caret in the document and the line it takes where one wraps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaretPlace {
    pub position: TextPosition,
    pub affinity: CaretAffinity,
}

/// A [`CaretPlace`] in layout offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LayoutPlace {
    pub at: LayoutPosition,
    pub affinity: CaretAffinity,
}

impl From<LayoutPosition> for LayoutPlace {
    fn from(at: LayoutPosition) -> Self {
        Self {
            at,
            affinity: CaretAffinity::Downstream,
        }
    }
}

/// The offsets a caret on a line can be at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineExtent {
    start: LayoutOffset,
    end: LayoutOffset,
    /// A break character ends the line; what is behind it is on the next.
    ends_in_break: bool,
}

impl SelectionManager {
    fn line(&self, (paragraph, line): (usize, usize)) -> Option<&LineLayout> {
        self.paragraphs.get(paragraph)?.lines.get(line)
    }

    /// The extent of a line, `None` for one that holds no offsets of its own,
    /// such as that of an empty paragraph.
    fn line_extent(&self, at: (usize, usize)) -> Option<LineExtent> {
        let paragraph = self.paragraphs.get(at.0)?;
        let line = paragraph.lines.get(at.1)?;
        let text = (line.fragments.iter())
            .map(|fragment| (fragment.start, fragment.end))
            .chain((line.tab_stops.iter()).map(|tab| (tab.start_offset, tab.end_offset)))
            .map(|(start, end)| (start.min(end), start.max(end)))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let is_last = at.1 + 1 == paragraph.lines.len();
        let (start, end, ends_in_break) = match (text, line.break_range) {
            (None, None) => return None,
            (Some((start, end)), None) => (start, end, false),
            // The range of a vertical line, and of one without glyphs, is that
            // of its text, which can be a break.
            (text, Some((from, to))) if line.vertical || text.is_none() => {
                let is_break = from < to
                    && match paragraph.text.get(from..to) {
                        Some(text) => ["\n", PAGE_BREAK_STR, COLUMN_BREAK_STR].contains(&text),
                        // The text is registered after the lines.
                        None => !line.vertical,
                    };
                (from, if is_break { from } else { to }, is_break)
            }
            (Some((start, end)), Some((from, to))) => (start.min(from), end.max(from), from < to),
            (None, Some(_)) => unreachable!("matched without text above"),
        };
        Some(LineExtent {
            start,
            // Nothing follows the last line for the caret behind a break.
            end: if is_last {
                end.max(paragraph.text.end())
            } else {
                end
            },
            ends_in_break: ends_in_break && !is_last,
        })
    }

    /// The line a caret at `offset` of `paragraph` is on.
    pub(super) fn line_at(
        &self,
        paragraph: usize,
        offset: LayoutOffset,
        affinity: CaretAffinity,
    ) -> Option<usize> {
        let last = self.paragraphs.get(paragraph)?.lines.len().checked_sub(1)?;
        let extent = |line| self.line_extent((paragraph, line));
        let mut line = (0..=last)
            .find(|&line| extent(line).is_some_and(|extent| offset <= extent.end))
            .unwrap_or(last);
        if affinity == CaretAffinity::Downstream {
            while extent(line).is_some_and(|extent| offset == extent.end && !extent.ends_in_break)
                && extent(line + 1).is_some_and(|next| next.start >= offset)
            {
                line += 1;
            }
        }
        Some(line)
    }

    /// The laid-out lines that one line of text consists of: the characters
    /// of a column for vertical text, which are lines of their own.
    pub(super) fn text_line(&self, (paragraph, line): (usize, usize)) -> Range<usize> {
        let follows = |line: usize| {
            let (Some(before), Some(after)) = (
                self.line((paragraph, line)),
                self.line((paragraph, line + 1)),
            ) else {
                return false;
            };
            let (above, below) = if before.vertical_reversed {
                (after, before)
            } else {
                (before, after)
            };
            before.vertical
                && after.vertical
                && !(self.line_extent((paragraph, line))).is_some_and(|it| it.ends_in_break)
                && (above.absolute_top + above.height - below.absolute_top).abs()
                    < 0.5 * above.height.min(below.height)
        };
        let start = (0..line).rev().find(|&at| !follows(at));
        let mut end = line;
        while follows(end) {
            end += 1;
        }
        start.map_or(0, |at| at + 1)..end + 1
    }

    /// The caret at `offset` of a line, on that line: before the break that
    /// ends it, and at its end where the next line starts there too.
    fn place_on_line(
        &self,
        (paragraph, line): (usize, usize),
        offset: LayoutOffset,
    ) -> LayoutPlace {
        let end = self.line_extent((paragraph, line)).map(|extent| extent.end);
        let offset = offset.min(end.unwrap_or(offset));
        let below = self.line_at(paragraph, offset, CaretAffinity::Downstream);
        LayoutPlace {
            at: LayoutPosition::new(paragraph, offset),
            affinity: if below.is_none_or(|it| self.text_line((paragraph, line)).contains(&it)) {
                CaretAffinity::Downstream
            } else {
                CaretAffinity::Upstream
            },
        }
    }

    /// The first (or last) place on the line of text that `at` is part of.
    pub(super) fn text_line_edge(&self, at: (usize, usize), first: bool) -> LayoutPlace {
        let (paragraph, _) = at;
        let lines = self.text_line(at);
        let line = if first { lines.start } else { lines.end - 1 };
        let extent = self.line_extent((paragraph, line)).unwrap_or_else(|| {
            let offset = (0..line)
                .rev()
                .find_map(|line| self.line_extent((paragraph, line)))
                .map_or(LayoutOffset::ZERO, |extent| extent.end);
            LineExtent {
                start: offset,
                end: offset,
                ends_in_break: false,
            }
        });
        let offset = if first { extent.start } else { extent.end };
        self.place_on_line((paragraph, line), offset)
    }

    /// The caret nearest to a point's coordinate along a line's text: `x`,
    /// or `y` in the coordinates of `top` for a vertical one.
    pub(super) fn place_nearest(
        &self,
        at: (usize, usize),
        along: f64,
        top: impl Fn(&LineLayout) -> f64,
    ) -> LayoutPlace {
        let Some(line) = self.line(at) else {
            return LayoutPosition::start(at.0).into();
        };
        let Some(extent) = self.line_extent(at) else {
            return self.text_line_edge(at, true);
        };
        let offset = if line.vertical {
            let middle = top(line) + line.height.max(1.0) / 2.0;
            let before = if line.vertical_reversed {
                along >= middle
            } else {
                along <= middle
            };
            if before {
                extent.start
            } else {
                extent.end
            }
        } else {
            self.offset_at_x(at, along).unwrap_or(extent.start)
        };
        self.place_on_line(at, offset)
    }

    /// The offset nearest to `x` on a horizontal line; one past the end of the
    /// line's text can lie behind the line break that ends it. Behind a page or
    /// column break it would be on a page or in a column not pointed at.
    fn offset_at_x(&self, at: (usize, usize), x: f64) -> Option<LayoutOffset> {
        let line = self.line(at)?;
        for tab in line.tab_stops.iter() {
            let (start, end) = (tab.start_x.min(tab.end_x), tab.end_x.max(tab.start_x));
            if x < start {
                break;
            }
            if x <= end {
                return Some(if x <= start + (end - start) / 2.0 {
                    tab.start_offset
                } else {
                    tab.end_offset
                });
            }
        }
        let first_tab = line.tab_stops.first();
        let Some(last) = line.fragments.last() else {
            if let Some((start, end)) = line.break_range {
                let width = line.cursor_width().max(SOFT_BREAK_MIN_HIT_WIDTH);
                return Some(if x <= line.start_x + width / 2.0 {
                    first_tab.map_or(start, |tab| tab.start_offset)
                } else {
                    end
                });
            }
            let last_tab = line.tab_stops.last();
            return first_tab.zip(last_tab).map(|(first, last)| {
                if x < first.start_x.min(first.end_x) {
                    first.start_offset
                } else {
                    last.end_offset
                }
            });
        };
        // A tab the text is behind.
        if let Some(tab) = first_tab.filter(|tab| {
            x < tab.start_x.min(tab.end_x)
                && line
                    .fragments
                    .iter()
                    .all(|fragment| fragment.x >= tab.start_x.min(tab.end_x))
        }) {
            return Some(tab.start_offset);
        }
        for fragment in line.fragments.iter() {
            if x < fragment.x {
                return Some(fragment.start);
            }
            if x <= fragment.x + fragment.width {
                return Some(self.resolve_position_in_fragment(fragment, x));
            }
        }
        let text = &self.paragraphs.get(at.0)?.text;
        Some(
            line.break_range
                .map_or(last.end, |(start, end)| match text.get(start..end) {
                    Some(PAGE_BREAK_STR | COLUMN_BREAK_STR) => start,
                    _ => end,
                }),
        )
    }

    /// Where along its line a caret is: x, or y on the page for a vertical
    /// one. What Up and Down keep.
    pub(super) fn along_line(&self, at: (usize, usize), offset: LayoutOffset) -> Option<f64> {
        let line = self.line(at)?;
        Some(if line.vertical {
            self.vertical_caret_top(at, offset)?
        } else {
            (self.caret_x_overrides.get(&at).copied())
                .unwrap_or_else(|| caret_x_for_line(line, offset))
        })
    }

    /// The page coordinate of a caret between the characters of a vertical
    /// line: the source edge of each, bottom-to-top ones being reversed.
    pub(super) fn vertical_caret_top(
        &self,
        at: (usize, usize),
        offset: LayoutOffset,
    ) -> Option<f64> {
        let line = self.line(at)?;
        let past_end = line
            .break_range
            .or_else(|| line.logical_source_range())
            .is_some_and(|(_, end)| offset >= end);
        Some(if past_end != line.vertical_reversed {
            line.content_top + line.content_height
        } else {
            line.content_top
        })
    }

    /// The line a caret is on.
    pub(super) fn line_of(&self, place: LayoutPlace) -> Option<(usize, usize)> {
        let line = self.line_at(place.at.paragraph, place.at.offset, place.affinity)?;
        Some((place.at.paragraph, line))
    }

    pub(super) fn is_vertical(&self, at: (usize, usize)) -> bool {
        self.line(at).is_some_and(|line| line.vertical)
    }
}
