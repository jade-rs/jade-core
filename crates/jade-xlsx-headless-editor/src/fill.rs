//! The fill handle's arithmetic: what goes into the cells a drag uncovers.
//!
//! Excel reads the source run and continues it. A run of numbers goes on as a
//! linear series — the difference of two, the least-squares trend of more; a
//! lone date steps a day at a time and a lone time an hour; a day, month or
//! quarter name from Excel's built-in lists goes round its list; text ending
//! in a number counts on, an ordinal (`1st`) with its ending (`2nd`); and
//! compatible seeds in a mixed selection continue in groups. Blanks retain
//! their places, and formulas repeat with their references moved. Each column
//! of a downward fill and each row of a rightward fill is its own sequence.
//!
//! Every filled cell also wears the format of the source cell it continues
//! from, with the source's period, as Excel's fill does.
//!
//! This lives beside the headless workbook rather than in the browser entry
//! point so the shells and the MCP server fill the same way.

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_layout::number_format::{
    calendar_fields, calendar_serial, date_format_kind, is_calendar_date_valid, DateFormatKind,
};
use jade_xlsx_reader::{
    translate_formula, Cell, CellRange, CellRef, CellValue, DateSystem, Sheet, StyleTable,
};

/// The direction a fill extends the source in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillAxis {
    /// The same columns, more rows.
    Rows,
    /// The same rows, more columns.
    Columns,
}

/// Which way `target` grows `source`, or `None` when it is not a fill: a fill
/// grows the source along one axis only, and never shrinks or moves it. A
/// target equal to the source is a fill of nothing.
pub fn fill_axis(source: CellRange, target: CellRange) -> Option<FillAxis> {
    let same_columns =
        target.start.column == source.start.column && target.end.column == source.end.column;
    let same_rows = target.start.row == source.start.row && target.end.row == source.end.row;
    let covers_rows = target.start.row <= source.start.row && target.end.row >= source.end.row;
    let covers_columns =
        target.start.column <= source.start.column && target.end.column >= source.end.column;
    if same_columns && covers_rows {
        Some(FillAxis::Rows)
    } else if same_rows && covers_columns {
        Some(FillAxis::Columns)
    } else {
        None
    }
}

/// One cell a fill writes.
#[derive(Debug, Clone, PartialEq)]
pub struct FillWrite {
    pub at: CellRef,
    pub value: CellInput,
    /// The style of the source cell this one continues from.
    pub style_index: Option<u32>,
}

/// What each cell of `target` outside `source` receives, in row order.
///
/// Both ranges are taken as normalised (start at the top-left). Dates use
/// the 1900 system.
pub fn plan_fill(
    sheet: &Sheet,
    styles: &StyleTable,
    source: CellRange,
    target: CellRange,
) -> Vec<FillWrite> {
    plan_fill_with_date_system(sheet, styles, source, target, DateSystem::Nineteen00)
}

pub(crate) fn plan_fill_with_date_system(
    sheet: &Sheet,
    styles: &StyleTable,
    source: CellRange,
    target: CellRange,
    dates: DateSystem,
) -> Vec<FillWrite> {
    let Some(axis) = fill_axis(source, target) else {
        return Vec::new();
    };
    let mut writes = Vec::new();
    match axis {
        FillAxis::Rows => {
            for column in source.start.column..=source.end.column {
                let run = (source.start.row..=source.end.row)
                    .map(|row| cell_at(sheet, CellRef::new(column, row)))
                    .collect::<Vec<_>>();
                let series = FillSequence::of(&run, sheet, styles, dates);
                for row in target.start.row..=target.end.row {
                    if (source.start.row..=source.end.row).contains(&row) {
                        continue;
                    }
                    let position = i64::from(row) - i64::from(source.start.row);
                    let at = CellRef::new(column, row);
                    let source_reference = |index| CellRef::new(column, source.start.row + index);
                    let value = series.value_at(position, &run, at, source_reference);
                    let style_index = Some(crate::effective_style(
                        sheet,
                        source_reference(pattern_index(position, run.len())),
                    ));
                    writes.push(FillWrite {
                        at,
                        value,
                        style_index,
                    });
                }
            }
        }
        FillAxis::Columns => {
            for row in source.start.row..=source.end.row {
                let run = (source.start.column..=source.end.column)
                    .map(|column| cell_at(sheet, CellRef::new(column, row)))
                    .collect::<Vec<_>>();
                let series = FillSequence::of(&run, sheet, styles, dates);
                for column in target.start.column..=target.end.column {
                    if (source.start.column..=source.end.column).contains(&column) {
                        continue;
                    }
                    let position = i64::from(column) - i64::from(source.start.column);
                    let at = CellRef::new(column, row);
                    let source_reference = |index| CellRef::new(source.start.column + index, row);
                    let value = series.value_at(position, &run, at, source_reference);
                    let style_index = Some(crate::effective_style(
                        sheet,
                        source_reference(pattern_index(position, run.len())),
                    ));
                    writes.push(FillWrite {
                        at,
                        value,
                        style_index,
                    });
                }
            }
        }
    }
    writes.sort_by_key(|write| (write.at.row, write.at.column));
    writes
}

/// Which source cell a position continues from when the source repeats
/// with its own period: `position` counted from the first source cell,
/// negative above or left of it.
fn pattern_index(position: i64, period: usize) -> u32 {
    position.rem_euclid(period as i64) as u32
}

fn cell_at(sheet: &Sheet, reference: CellRef) -> Option<&Cell> {
    sheet.cell_at(reference)
}

struct SeriesSegment {
    series: Series,
    len: usize,
}

struct SeriesSlot {
    segment: usize,
    offset: usize,
}

enum FillSequence {
    Whole(Series),
    Mixed {
        segments: Vec<SeriesSegment>,
        slots: Vec<Option<SeriesSlot>>,
    },
}

impl FillSequence {
    fn of(run: &[Option<&Cell>], sheet: &Sheet, styles: &StyleTable, dates: DateSystem) -> Self {
        let whole = Series::fit(run, sheet, styles, dates);
        if run.len() == 1 || !matches!(whole, Series::Repeat) {
            return Self::Whole(whole);
        }

        let mut segments = Vec::new();
        let mut slots = Vec::with_capacity(run.len());
        let mut seeds = Vec::new();
        let mut pattern: Option<SeedPattern<'_>> = None;
        for &cell in run {
            let Some(seed) =
                cell.filter(|cell| cell.formula.is_some() || cell.value != CellValue::Empty)
            else {
                slots.push(None);
                continue;
            };
            let next = SeedPattern::of(seed, sheet, styles);
            if let Some(shared) = pattern.and_then(|current| current.common(next)) {
                pattern = Some(shared);
            } else {
                if !seeds.is_empty() {
                    segments.push(fit_segment(&seeds, sheet, styles, dates));
                    seeds.clear();
                }
                pattern = Some(next);
            }
            slots.push(Some(SeriesSlot {
                segment: segments.len(),
                offset: seeds.len(),
            }));
            seeds.push(cell);
        }
        if !seeds.is_empty() {
            segments.push(fit_segment(&seeds, sheet, styles, dates));
        }
        if segments
            .iter()
            .all(|part| matches!(part.series, Series::Repeat))
        {
            Self::Whole(Series::Repeat)
        } else {
            Self::Mixed { segments, slots }
        }
    }

    fn value_at(
        &self,
        position: i64,
        run: &[Option<&Cell>],
        at: CellRef,
        source_reference: impl Fn(u32) -> CellRef,
    ) -> CellInput {
        let index = pattern_index(position, run.len());
        let generated = match self {
            Self::Whole(series) => series.value_at(position),
            Self::Mixed { segments, slots } => slots[index as usize].as_ref().and_then(|slot| {
                let segment = &segments[slot.segment];
                let cycle = position.div_euclid(run.len() as i64);
                segment
                    .series
                    .value_at(cycle * segment.len as i64 + slot.offset as i64)
            }),
        };
        generated.unwrap_or_else(|| repeat_value(run[index as usize], source_reference(index), at))
    }
}

fn fit_segment(
    seeds: &[Option<&Cell>],
    sheet: &Sheet,
    styles: &StyleTable,
    dates: DateSystem,
) -> SeriesSegment {
    let mut series = Series::fit(seeds, sheet, styles, dates);
    if let (
        Series::Repeat,
        [Some(Cell {
            value: CellValue::Number(number),
            formula: None,
            ..
        })],
    ) = (&series, seeds)
    {
        series = Series::Linear {
            intercept: *number,
            slope: 1.0,
        };
    }
    SeriesSegment {
        series,
        len: seeds.len(),
    }
}

#[derive(Clone, Copy)]
enum SeedPattern<'a> {
    Number(NumberSeriesKind),
    Text {
        lists: u32,
        quarter: Option<QuarterSeed<'a>>,
        counter: Option<CounterSeed<'a>>,
    },
    Literal,
}

impl<'a> SeedPattern<'a> {
    fn of(cell: &'a Cell, sheet: &Sheet, styles: &StyleTable) -> Self {
        match (&cell.value, &cell.formula) {
            (CellValue::Number(value), None) => Self::Number(NumberSeriesKind::from(
                number_date_kind(*value, cell, sheet, styles),
            )),
            (CellValue::Text(text), None) => {
                let lists = BUILT_IN_LISTS
                    .iter()
                    .enumerate()
                    .fold(0, |mask, (index, list)| {
                        mask | if list_entry(list, text).is_some() {
                            1 << index
                        } else {
                            0
                        }
                    });
                let quarter = quarter_seed(text);
                let counter = counter_seed(text);
                if lists != 0 || quarter.is_some() || counter.is_some() {
                    Self::Text {
                        lists,
                        quarter,
                        counter,
                    }
                } else {
                    Self::Literal
                }
            }
            _ => Self::Literal,
        }
    }

    fn common(self, other: Self) -> Option<Self> {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) if a == b => Some(self),
            (Self::Literal, Self::Literal) => Some(self),
            (
                Self::Text {
                    lists,
                    quarter,
                    counter,
                },
                Self::Text {
                    lists: other_lists,
                    quarter: other_quarter,
                    counter: other_counter,
                },
            ) => {
                let lists = lists & other_lists;
                let quarter = quarter
                    .filter(|seed| other_quarter.is_some_and(|other| seed.same_pattern(&other)));
                let counter = counter
                    .filter(|seed| other_counter.is_some_and(|other| seed.same_pattern(&other)));
                (lists != 0 || quarter.is_some() || counter.is_some()).then_some(Self::Text {
                    lists,
                    quarter,
                    counter,
                })
            }
            _ => None,
        }
    }
}

/// How one run continues.
#[derive(Debug, Clone, PartialEq)]
enum Series {
    /// `intercept + slope × position`, position counted from the first
    /// source cell.
    Linear {
        intercept: f64,
        slope: f64,
    },
    Clock {
        intercept: f64,
        slope: f64,
    },
    Calendar {
        step: CalendarStep,
        time: f64,
        time_step: f64,
        dates: DateSystem,
    },
    /// Text whose number counts along a line, the words around it kept.
    Counting {
        prefix: String,
        suffix: String,
        /// Digits to pad to, when the source was zero-padded.
        width: usize,
        /// `1st`, `2nd`, `3rd`: the suffix starts with the number's ordinal
        /// ending, which follows the number.
        ordinal: bool,
        full_width: bool,
        intercept: f64,
        slope: f64,
    },
    /// Names from one of Excel's built-in lists, going round it `step`
    /// entries at a time from `start`.
    List {
        list: &'static [&'static str],
        start: usize,
        step: i64,
        leading_spaces: usize,
    },
    Quarter {
        prefix: String,
        suffix: String,
        first_digit: char,
        start: usize,
        step: i64,
    },
    /// The source repeated with its own period.
    Repeat,
}

/// Excel's built-in custom lists (File ▸ Options ▸ Advanced ▸ Edit Custom
/// Lists) in an English and a Japanese Excel. `1月`…`12月` and the quarters
/// would otherwise count on past their last entry.
pub const BUILT_IN_LISTS: &[&[&str]] = &[
    &["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    &[
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ],
    &[
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    &[
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
    &["日", "月", "火", "水", "木", "金", "土"],
    &[
        "日曜日",
        "月曜日",
        "火曜日",
        "水曜日",
        "木曜日",
        "金曜日",
        "土曜日",
    ],
    &[
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    &["第1四半期", "第2四半期", "第3四半期", "第4四半期"],
    &[
        "睦月",
        "如月",
        "弥生",
        "卯月",
        "皐月",
        "水無月",
        "文月",
        "葉月",
        "長月",
        "神無月",
        "霜月",
        "師走",
    ],
    &[
        "子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥",
    ],
    &["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"],
];

fn list_entry(list: &[&str], text: &str) -> Option<usize> {
    let text = text.trim_matches(' ');
    list.iter()
        .position(|entry| entry.eq_ignore_ascii_case(text))
}

/// The run going round `list`, when every text is an entry of it in the
/// same list and each step is the same counted round the list: `Sat,
/// Sun` steps one, `Mon, Wed, Fri` two. `May` alone is taken as the short
/// month it is first listed as; `May, June` as the long months.
fn list_series(list: &'static [&'static str], texts: &[&str]) -> Option<Series> {
    let entries = texts
        .iter()
        .map(|text| list_entry(list, text))
        .collect::<Option<Vec<_>>>()?;
    let first = texts.first()?;
    Some(Series::List {
        list,
        start: entries[0],
        step: cyclic_step(entries.into_iter(), list.len())?,
        leading_spaces: first.len() - first.trim_start_matches(' ').len(),
    })
}

fn cyclic_step(indices: impl Iterator<Item = usize>, period: usize) -> Option<i64> {
    let mut indices = indices.map(|index| index as i64);
    let mut previous = indices.next()?;
    let Some(next) = indices.next() else {
        return Some(1);
    };
    let period = period as i64;
    let step = (next - previous).rem_euclid(period);
    previous = next;
    for index in indices {
        if (index - previous).rem_euclid(period) != step {
            return None;
        }
        previous = index;
    }
    Some(step)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuarterFamily {
    Latin,
    WideLatin,
    Japanese,
}

#[derive(Clone, Copy)]
struct QuarterSeed<'a> {
    family: QuarterFamily,
    prefix: &'a str,
    suffix: &'a str,
    index: usize,
    full_width_digit: bool,
}

impl QuarterSeed<'_> {
    fn same_pattern(&self, other: &Self) -> bool {
        self.family == other.family && self.suffix == other.suffix
    }
}

fn quarter_seed(text: &str) -> Option<QuarterSeed<'_>> {
    let text = text.trim_end_matches(' ');
    let head = text.trim_start_matches(' ');
    let marker = head.chars().next()?;
    let tail = &head[marker.len_utf8()..];
    let (family, digits) = match marker {
        'Q' | 'q' => (QuarterFamily::Latin, tail.trim_start_matches(' ')),
        'Ｑ' | 'ｑ' => (
            QuarterFamily::WideLatin,
            tail.trim_start_matches([' ', '　']),
        ),
        '第' => (QuarterFamily::Japanese, tail),
        _ => return None,
    };
    let digit = digits.chars().next()?;
    let suffix = &digits[digit.len_utf8()..];
    let (index, full_width_digit) = match digit {
        '1'..='4' => (digit as usize - '1' as usize, false),
        '１'..='４' => (digit as usize - '１' as usize, true),
        _ => return None,
    };
    if match family {
        QuarterFamily::Japanese => suffix != "四半期",
        _ => suffix.chars().any(|c| matches!(c, '0'..='9' | '０'..='９')),
    } {
        return None;
    }
    Some(QuarterSeed {
        family,
        prefix: &text[..text.len() - digits.len()],
        suffix,
        index,
        full_width_digit,
    })
}

fn quarter_series(texts: &[&str]) -> Option<Series> {
    let seeds = texts
        .iter()
        .map(|text| quarter_seed(text))
        .collect::<Option<Vec<_>>>()?;
    let first = seeds.first()?;
    if seeds.iter().any(|seed| !first.same_pattern(seed)) {
        return None;
    }
    let Some(step) = cyclic_step(seeds.iter().map(|seed| seed.index), 4) else {
        return Some(Series::Repeat);
    };
    let (prefix, first_digit) = match first.family {
        QuarterFamily::Latin => (first.prefix.to_owned(), '1'),
        QuarterFamily::WideLatin => (first.prefix.replace(' ', "　"), '１'),
        QuarterFamily::Japanese => (
            first.prefix.to_owned(),
            if first.full_width_digit { '１' } else { '1' },
        ),
    };
    Some(Series::Quarter {
        prefix,
        suffix: first.suffix.to_owned(),
        first_digit,
        start: first.index,
        step,
    })
}

impl Series {
    fn fit(run: &[Option<&Cell>], sheet: &Sheet, styles: &StyleTable, dates: DateSystem) -> Series {
        if let Some(numbers) = run
            .iter()
            .map(|cell| match cell {
                Some(
                    cell @ Cell {
                        value: CellValue::Number(number),
                        formula: None,
                        ..
                    },
                ) => Some((*number, number_date_kind(*number, cell, sheet, styles))),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
        {
            return fit_numbers(&numbers, dates);
        }

        if let Some(texts) = run
            .iter()
            .map(|cell| match cell {
                Some(Cell {
                    value: CellValue::Text(text),
                    formula: None,
                    ..
                }) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
        {
            if let Some(series) = quarter_series(&texts)
                .or_else(|| {
                    BUILT_IN_LISTS
                        .iter()
                        .find_map(|list| list_series(list, &texts))
                })
                .or_else(|| counting_series(&texts))
            {
                return series;
            }
        }

        Series::Repeat
    }

    fn value_at(&self, position: i64) -> Option<CellInput> {
        Some(match self {
            Series::Linear { intercept, slope } => {
                CellInput::Number(round_to_15_digits(intercept + slope * position as f64))
            }
            Series::Clock { intercept, slope } => {
                let value = intercept + slope * position as f64;
                let serial = if value < 0.0 {
                    value.rem_euclid(1.0)
                } else {
                    value
                };
                CellInput::Number(round_to_15_digits(serial))
            }
            Series::Calendar {
                step,
                time,
                time_step,
                dates,
            } => {
                let day = step.day_at(position, *dates)?;
                let serial = round_to_15_digits(day + (time + time_step * position as f64));
                calendar_fields(serial, *dates)?;
                CellInput::Number(serial)
            }
            Series::Counting {
                prefix,
                suffix,
                width,
                ordinal,
                full_width,
                intercept,
                slope,
            } => {
                // Counting down goes through zero and back up: Excel keeps
                // the minus sign out of `Item 1`, `Item 0`, `Item 1`.
                let number = (intercept + slope * position as f64).round().abs() as u64;
                let ending = if *ordinal { ordinal_ending(number) } else { "" };
                if *full_width {
                    let mut text = prefix.clone();
                    text.extend(
                        format!("{number:0width$}{ending}", width = *width)
                            .chars()
                            .map(|c| {
                                char::from_u32(c as u32 + 0xFEE0).expect("ASCII digit or ending")
                            }),
                    );
                    text.push_str(suffix);
                    CellInput::Text(text)
                } else {
                    CellInput::Text(format!(
                        "{prefix}{number:0width$}{ending}{suffix}",
                        width = *width
                    ))
                }
            }
            Series::List {
                list,
                start,
                step,
                leading_spaces,
            } => {
                let index = (*start as i64 + step * position).rem_euclid(list.len() as i64);
                let entry = list[index as usize];
                CellInput::Text(format!("{:width$}{entry}", "", width = *leading_spaces))
            }
            Series::Quarter {
                prefix,
                suffix,
                first_digit,
                start,
                step,
            } => {
                let index = (*start as i64 + step * position).rem_euclid(4) as u32;
                let digit = char::from_u32(*first_digit as u32 + index).expect("quarter digit");
                CellInput::Text(format!("{prefix}{digit}{suffix}"))
            }
            Series::Repeat => return None,
        })
    }
}

fn repeat_value(cell: Option<&Cell>, source: CellRef, at: CellRef) -> CellInput {
    let Some(cell) = cell else {
        return CellInput::Blank;
    };
    if let Some(formula) = &cell.formula {
        return CellInput::Formula(translate_formula(formula, source, at));
    }
    match &cell.value {
        CellValue::Number(number) => CellInput::Number(*number),
        CellValue::Text(text) => CellInput::Text(text.clone()),
        CellValue::Bool(flag) => CellInput::Bool(*flag),
        CellValue::Error(error) => CellInput::Text(error.clone()),
        CellValue::Empty => CellInput::Blank,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberSeriesKind {
    General,
    Calendar,
    Clock,
}

impl From<Option<DateFormatKind>> for NumberSeriesKind {
    fn from(format: Option<DateFormatKind>) -> Self {
        match format {
            Some(DateFormatKind::Calendar | DateFormatKind::CalendarAndClock) => Self::Calendar,
            Some(DateFormatKind::Clock) => Self::Clock,
            None => Self::General,
        }
    }
}

fn number_date_kind(
    number: f64,
    cell: &Cell,
    sheet: &Sheet,
    styles: &StyleTable,
) -> Option<DateFormatKind> {
    if number < 0.0 {
        return None;
    }
    styles
        .cell_format(sheet.effective_style_index(cell.reference, cell.style_index))
        .and_then(|format| styles.number_format_code(format))
        .and_then(date_format_kind)
}

fn fit_numbers(seeds: &[(f64, Option<DateFormatKind>)], dates: DateSystem) -> Series {
    let (first, format) = seeds[0];
    if seeds.len() == 1 {
        return match format {
            Some(DateFormatKind::Calendar) => fit_calendar(&[first.floor()], dates),
            Some(DateFormatKind::CalendarAndClock) => fit_calendar(&[first], dates),
            Some(DateFormatKind::Clock) => Series::Clock {
                intercept: first,
                slope: 1.0 / 24.0,
            },
            None => Series::Repeat,
        };
    }
    let kind = NumberSeriesKind::from(format);
    if seeds
        .iter()
        .any(|&(_, format)| NumberSeriesKind::from(format) != kind)
    {
        return Series::Repeat;
    }
    let mut values: Vec<_> = seeds.iter().map(|&(number, _)| number).collect();
    if kind == NumberSeriesKind::Clock {
        return clock_series(&values);
    }
    if seeds
        .iter()
        .any(|&(_, format)| format == Some(DateFormatKind::Calendar))
    {
        let time = seeds
            .iter()
            .find_map(|&(value, format)| {
                (format == Some(DateFormatKind::CalendarAndClock)).then(|| value.fract())
            })
            .unwrap_or(0.0);
        for value in &mut values {
            *value = value.floor() + time;
        }
    }
    if kind == NumberSeriesKind::Calendar {
        return fit_calendar(&values, dates);
    }
    let (intercept, slope) = least_squares(&values);
    Series::Linear { intercept, slope }
}

#[derive(Debug, Clone, PartialEq)]
enum CalendarStep {
    Days {
        start: f64,
        stride: f64,
    },
    Months {
        start: i64,
        stride: i64,
        day: MonthDay,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum MonthDay {
    Day(u32),
    Last,
}

impl CalendarStep {
    fn day_at(&self, position: i64, dates: DateSystem) -> Option<f64> {
        match self {
            Self::Days { start, stride } => Some(start + stride * position as f64),
            Self::Months { start, stride, day } => {
                let month = start + stride * position;
                match day {
                    MonthDay::Day(day) => {
                        let year = u32::try_from(month.div_euclid(12)).ok()?;
                        let month = month.rem_euclid(12) as u32 + 1;
                        (1..=*day)
                            .rev()
                            .find_map(|day| calendar_serial(year, month, day, dates))
                    }
                    MonthDay::Last => {
                        let next = month + 1;
                        let year = u32::try_from(next.div_euclid(12)).ok()?;
                        let month = next.rem_euclid(12) as u32 + 1;
                        calendar_serial(year, month, 1, dates).map(|first| first - 1.0)
                    }
                }
            }
        }
    }
}

fn fit_calendar(values: &[f64], dates: DateSystem) -> Series {
    let first = values[0];
    let time = first.fract();
    let time_step = values.get(1).map_or(0.0, |next| next.fract() - time);
    if let Some(step) = fit_months(values, dates) {
        return Series::Calendar {
            step,
            time,
            time_step: if values.len() == 2 { time_step } else { 0.0 },
            dates,
        };
    }

    let stride = values
        .get(1)
        .map_or(1.0, |next| next.floor() - first.floor());
    if values
        .windows(2)
        .any(|pair| pair[1].floor() - pair[0].floor() != stride)
    {
        return Series::Repeat;
    }
    let tolerance = 2e-14 * values.iter().copied().fold(1.0, f64::max);
    let time_errors = || {
        values
            .windows(2)
            .map(|pair| pair[1].fract() - pair[0].fract() - time_step)
    };
    let time_step = if time_errors().all(|error| error.abs() <= tolerance) {
        time_step
    } else if time_errors().all(|error| (error - error.round()).abs() <= tolerance) {
        return Series::Repeat;
    } else {
        0.0
    };
    Series::Calendar {
        step: CalendarStep::Days {
            start: first.floor(),
            stride,
        },
        time,
        time_step,
        dates,
    }
}

fn fit_months(values: &[f64], dates: DateSystem) -> Option<CalendarStep> {
    if values.len() < 2 {
        return None;
    }
    let fields = values
        .iter()
        .map(|&value| {
            let day = value.floor();
            if day == 0.0 && dates == DateSystem::Nineteen00 {
                // Excel treats serial zero as January day zero when filling.
                Some([1900, 1, 0, 0, 0, 0])
            } else {
                calendar_fields(day, dates)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let [first, second, ..] = fields.as_slice() else {
        return None;
    };
    let month_index = |[year, month, ..]: &[u32; 6]| i64::from(*year) * 12 + i64::from(*month) - 1;
    let start = month_index(first);
    let stride = month_index(second) - start;
    if stride == 0
        || fields
            .windows(2)
            .any(|pair| month_index(&pair[1]) - month_index(&pair[0]) != stride)
    {
        return None;
    }
    let day = if fields
        .iter()
        .all(|&[year, month, day, ..]| !is_calendar_date_valid(year, month, day + 1, dates))
    {
        MonthDay::Last
    } else if fields.iter().all(|&[_, _, day, ..]| day == first[2]) {
        MonthDay::Day(first[2])
    } else {
        return None;
    };
    Some(CalendarStep::Months { start, stride, day })
}

fn clock_series(numbers: &[f64]) -> Series {
    let intercept = numbers[0];
    let slope = (numbers[1] - intercept) % 1.0;
    let tolerance = 2e-14 * numbers.iter().copied().fold(1.0, f64::max);
    if numbers.windows(2).all(|pair| {
        let difference = (pair[1] - pair[0]) - slope;
        (difference - difference.round()).abs() <= tolerance
    }) {
        Series::Clock { intercept, slope }
    } else {
        Series::Repeat
    }
}

fn ordinal_rest(number: u64, suffix: &str) -> Option<&str> {
    let mut chars = suffix.chars();
    let ending = [chars.next()?, chars.next()?];
    let rest = chars.as_str();
    (ending
        .into_iter()
        .map(|c| narrow_ascii(c).to_ascii_lowercase())
        .eq(ordinal_ending(number).chars())
        && (rest.is_empty() || rest.starts_with(' ')))
    .then_some(rest)
}

fn ordinal_ending(number: u64) -> &'static str {
    match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

/// The line through `(0, y₀), (1, y₁), …` that minimises the squared error —
/// exact for an arithmetic progression, the trend Excel extends otherwise.
fn least_squares(values: &[f64]) -> (f64, f64) {
    let count = values.len() as f64;
    let x_mean = (count - 1.0) / 2.0;
    let y_mean = values.iter().sum::<f64>() / count;
    let mut covariance = 0.0;
    let mut variance = 0.0;
    for (index, value) in values.iter().enumerate() {
        let dx = index as f64 - x_mean;
        covariance += dx * (value - y_mean);
        variance += dx * dx;
    }
    let slope = if variance == 0.0 {
        0.0
    } else {
        covariance / variance
    };
    (y_mean - slope * x_mean, slope)
}

/// Excel keeps fifteen significant digits; rounding to them turns the
/// `3.0000000000000004` a trend fit can produce back into the `3` a person
/// typed.
fn round_to_15_digits(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    format!("{value:.14e}").parse().unwrap_or(value)
}

fn narrow_ascii(c: char) -> char {
    if matches!(c, '！'..='～') {
        char::from_u32(c as u32 - 0xFEE0).expect("full-width ASCII")
    } else {
        c
    }
}

#[derive(Clone, Copy)]
struct CounterSeed<'a> {
    prefix: &'a str,
    suffix: &'a str,
    ordinal: bool,
    full_width: bool,
    value: u64,
    width: usize,
}

impl CounterSeed<'_> {
    fn same_pattern(&self, other: &Self) -> bool {
        self.ordinal == other.ordinal
            && self
                .prefix
                .trim_matches(' ')
                .eq_ignore_ascii_case(other.prefix.trim_matches(' '))
            && self
                .suffix
                .trim_matches(' ')
                .eq_ignore_ascii_case(other.suffix.trim_matches(' '))
    }
}

fn counter_seed(text: &str) -> Option<CounterSeed<'_>> {
    let is_digit = |c| narrow_ascii(c).is_ascii_digit();
    let (index, digit) = text.char_indices().rfind(|&(_, c)| is_digit(c))?;
    let end = index + digit.len_utf8();
    let start = text[..end]
        .char_indices()
        .rfind(|&(_, c)| !is_digit(c))
        .map_or(0, |(index, c)| index + c.len_utf8());
    let digits = &text[start..end];
    let digit_count = digits.chars().count();
    if digit_count > 15 {
        return None;
    }
    let value = digits.chars().fold(0, |value, digit| {
        value * 10 + u64::from(narrow_ascii(digit) as u32 - '0' as u32)
    });
    let prefix = &text[..start];
    let suffix = &text[end..];
    let ordinal_rest = if prefix.is_empty() {
        ordinal_rest(value, suffix)
    } else {
        None
    };
    let first_digit = digits.chars().next()?;
    let ordinal = ordinal_rest.is_some();
    Some(CounterSeed {
        prefix,
        suffix: ordinal_rest.unwrap_or_else(|| suffix.trim_end_matches(' ')),
        ordinal,
        full_width: !first_digit.is_ascii_digit(),
        value,
        width: if !ordinal && narrow_ascii(first_digit) == '0' {
            digit_count
        } else {
            0
        },
    })
}

fn counting_series(texts: &[&str]) -> Option<Series> {
    let seeds = texts
        .iter()
        .map(|text| counter_seed(text))
        .collect::<Option<Vec<_>>>()?;
    let first = seeds.first()?;
    if !seeds.iter().all(|seed| first.same_pattern(seed)) {
        return None;
    }
    let step = seeds
        .get(1)
        .map_or(1, |next| next.value as i64 - first.value as i64);
    if seeds
        .windows(2)
        .any(|pair| pair[1].value as i64 - pair[0].value as i64 != step)
    {
        return Some(Series::Repeat);
    }
    Some(Series::Counting {
        prefix: first.prefix.to_owned(),
        suffix: first.suffix.to_owned(),
        ordinal: first.ordinal,
        full_width: first.full_width,
        width: first.width,
        intercept: first.value as f64,
        slope: step as f64,
    })
}
