//! Evaluate supported conditional rules once through the shared layout path.

use crate::visual_format::{PreparedVisual, VisualOutcome};
use crate::{ResolvedFill, ResolvedFont};
pub use jade_xlsx_calc::conditional::FormulaRuleMatches;
use jade_xlsx_reader::{
    conditional_format::{ConditionalRule, DifferentialBorder, DifferentialStyle},
    Border, CellRange, CellRef, CellValue, Sheet, StyleTable,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankConditionalRule {
    pub ranges: Vec<CellRange>,
    pub style: DifferentialStyle,
    pub stop_if_true: bool,
    /// A formula rule holds only at these cells of its ranges (sorted).
    #[serde(default)]
    pub cells: Option<Vec<CellRef>>,
}

impl BlankConditionalRule {
    fn applies_to(&self, reference: CellRef) -> bool {
        self.ranges.iter().any(|range| range.contains(reference))
            && self
                .cells
                .as_ref()
                .is_none_or(|cells| cells.binary_search(&reference).is_ok())
    }
}

struct PreparedRule<'a> {
    ranges: &'a [CellRange],
    rule: &'a ConditionalRule,
    visual: Option<Result<PreparedVisual, String>>,
    /// What a rule ranking cells against the rest of its range compares
    /// with: `top10`, `aboveAverage`, `duplicateValues`, `uniqueValues`.
    ranked: Option<Ranked>,
    /// Where a formula rule holds, once evaluated.
    formula: Option<FormulaRuleMatches>,
    /// A formula rule that was evaluated but would not parse.
    formula_failed: bool,
}

enum Ranked {
    /// Numbers at or past this one match.
    Threshold { value: f64, bottom: bool },
    /// Above (or below) this, or equal to it as well.
    Average {
        value: f64,
        below: bool,
        inclusive: bool,
    },
    /// Values seen more than once in the range, compared as Excel does:
    /// numbers exactly, text without case.
    Repeated { keys: Vec<String>, unique: bool },
    /// No numbers to rank: nothing matches.
    Nothing,
}

impl Ranked {
    fn new(rule: &ConditionalRule, ranges: &[CellRange], sheet: &Sheet) -> Option<Self> {
        let cells = || {
            sheet
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .filter(|cell| ranges.iter().any(|range| range.contains(cell.reference)))
                .map(|cell| &cell.value)
        };
        let numbers = || {
            let mut values: Vec<f64> = cells()
                .filter_map(|value| match value {
                    CellValue::Number(number) if number.is_finite() => Some(*number),
                    _ => None,
                })
                .collect();
            values.sort_by(f64::total_cmp);
            values
        };
        let ranking = &rule.ranking;
        Some(match rule.rule_type.as_str() {
            "top10" => {
                let values = numbers();
                let rank = ranking.rank.unwrap_or(10) as usize;
                // A percent counts down to whole cells, but always one.
                let count = if ranking.percent {
                    (values.len() * rank / 100).max(1)
                } else {
                    rank.max(1)
                }
                .min(values.len());
                if count == 0 {
                    Ranked::Nothing
                } else if ranking.bottom {
                    Ranked::Threshold {
                        value: values[count - 1],
                        bottom: true,
                    }
                } else {
                    Ranked::Threshold {
                        value: values[values.len() - count],
                        bottom: false,
                    }
                }
            }
            "aboveAverage" => {
                let values = numbers();
                if values.is_empty() {
                    return Some(Ranked::Nothing);
                }
                let count = values.len() as f64;
                let mean = values.iter().sum::<f64>() / count;
                let offset = match ranking.std_dev {
                    Some(deviations) if values.len() > 1 => {
                        let variance = values
                            .iter()
                            .map(|value| (value - mean).powi(2))
                            .sum::<f64>()
                            / (count - 1.0);
                        f64::from(deviations) * variance.sqrt()
                    }
                    _ => 0.0,
                };
                Ranked::Average {
                    value: if ranking.below_average {
                        mean - offset
                    } else {
                        mean + offset
                    },
                    below: ranking.below_average,
                    inclusive: ranking.equal_average,
                }
            }
            "duplicateValues" | "uniqueValues" => {
                let mut keys: Vec<String> = cells().filter_map(repeat_key).collect();
                keys.sort();
                let mut repeated: Vec<String> = keys
                    .windows(2)
                    .filter(|pair| pair[0] == pair[1])
                    .map(|pair| pair[0].clone())
                    .collect();
                repeated.dedup();
                Ranked::Repeated {
                    keys: repeated,
                    unique: rule.rule_type == "uniqueValues",
                }
            }
            _ => return None,
        })
    }

    fn matches(&self, value: &CellValue) -> bool {
        match self {
            Ranked::Nothing => false,
            Ranked::Threshold { value: at, bottom } => match value {
                CellValue::Number(number) if number.is_finite() => {
                    if *bottom {
                        number <= at
                    } else {
                        number >= at
                    }
                }
                _ => false,
            },
            Ranked::Average {
                value: at,
                below,
                inclusive,
            } => match value {
                CellValue::Number(number) if number.is_finite() => {
                    (*inclusive && number == at) || if *below { number < at } else { number > at }
                }
                _ => false,
            },
            Ranked::Repeated { keys, unique } => match repeat_key(value) {
                Some(key) => keys.binary_search(&key).is_ok() != *unique,
                None => false,
            },
        }
    }
}

/// How `duplicateValues` tells values apart; blanks are never counted.
fn repeat_key(value: &CellValue) -> Option<String> {
    match value {
        CellValue::Empty => None,
        CellValue::Number(number) => Some(format!("n{number}")),
        CellValue::Text(text) if text.is_empty() => None,
        CellValue::Text(text) => Some(format!("t{}", text.to_lowercase())),
        CellValue::Bool(value) => Some(format!("b{value}")),
        CellValue::Error(error) => Some(format!("e{error}")),
    }
}

/// What rules that read past their own cell — formulas, ranks, colour scales
/// — came to at each cell they cover, as a hash: a value changing elsewhere
/// changes a cell where, and only where, this does. `None` where a sheet has
/// no such rule, or a layout came without it. Like
/// [`CellIndex`](crate::CellIndex), never part of what a layout says.
#[derive(Debug, Clone, Default)]
pub struct RuleOutcomes {
    cells: Option<Vec<(CellRef, u64)>>,
    /// The columns and rows formulas were decided over.
    pub(crate) extent: (u32, u32),
}

impl PartialEq for RuleOutcomes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl RuleOutcomes {
    /// The rows where `now` differs, or `None` when the two do not cover the
    /// same cells in the same order. `typed` rows may hold other cells.
    pub(crate) fn changed_rows(
        &self,
        now: &Self,
        typed: &std::collections::BTreeSet<u32>,
    ) -> Option<std::collections::BTreeSet<u32>> {
        let kept = |outcomes: &'_ Self| -> Option<Vec<(CellRef, u64)>> {
            let outcomes = outcomes.cells.as_ref()?;
            let elsewhere = outcomes.iter().filter(|(at, _)| !typed.contains(&at.row));
            Some(elsewhere.copied().collect())
        };
        let (was, now) = (kept(self)?, kept(now)?);
        if was.len() != now.len() {
            return None;
        }
        let mut rows = typed.clone();
        for ((was_at, was), (at, now)) in was.iter().zip(&now) {
            if was_at != at {
                return None;
            }
            if was != now {
                rows.insert(at.row);
            }
        }
        Some(rows)
    }
}

pub struct ConditionalStyles<'a> {
    rules: Vec<PreparedRule<'a>>,
    styles: &'a StyleTable,
}

/// Whether a rule is decided by a formula the layout cannot evaluate itself:
/// `expression`, `timePeriod`, or `cellIs` against a reference.
pub fn is_formula_rule(rule: &ConditionalRule) -> bool {
    jade_xlsx_calc::conditional::rule_formula(rule, CellRef::new(0, 0)).is_some()
}

/// Whether a rule holds at a cell because of that cell's own value alone,
/// not by a formula or by how the value ranks in the rule's range.
pub(crate) fn reads_only_its_cell(rule: &ConditionalRule) -> bool {
    let known = matches!(
        rule.rule_type.as_str(),
        "containsBlanks"
            | "notContainsBlanks"
            | "containsErrors"
            | "notContainsErrors"
            | "containsText"
            | "notContainsText"
            | "beginsWith"
            | "endsWith"
            | "cellIs"
    );
    known && rule.visual.is_none() && !is_formula_rule(rule)
}

impl<'a> ConditionalStyles<'a> {
    /// Rules a formula decides are left undecided.
    pub fn new(sheet: &'a Sheet, styles: &'a StyleTable) -> Self {
        Self::with_formula_matches(sheet, styles, None)
    }

    /// With the formula rules evaluated (see
    /// [`jade_xlsx_calc::conditional::conditional_formula_matches`]).
    pub fn with_formula_matches(
        sheet: &'a Sheet,
        styles: &'a StyleTable,
        matches: Option<Vec<FormulaRuleMatches>>,
    ) -> Self {
        let evaluated = matches.is_some();
        let mut matches = matches.unwrap_or_default();
        let mut rules: Vec<_> = sheet
            .conditional_formats
            .iter()
            .enumerate()
            .flat_map(|(format_index, format)| {
                format
                    .rules
                    .iter()
                    .enumerate()
                    .map(move |(rule_index, rule)| {
                        (format.ranges.as_slice(), rule, (format_index, rule_index))
                    })
            })
            .collect();
        rules.sort_by_key(|(_, rule, _)| rule.priority);
        let mut samples: Vec<(&[CellRange], Vec<f64>)> = Vec::new();
        let rules = rules
            .into_iter()
            .map(|(ranges, rule, (format_index, rule_index))| {
                let formula = matches
                    .iter()
                    .position(|found| found.format == format_index && found.rule == rule_index)
                    .map(|index| matches.swap_remove(index));
                let formula_failed = evaluated && formula.is_none() && is_formula_rule(rule);
                let visual = rule.visual.as_ref().map(|_| {
                    if let Some(issue) = support_issue(rule, styles) {
                        return Err(issue);
                    }
                    let index = if let Some(index) =
                        samples.iter().position(|(other, _)| *other == ranges)
                    {
                        index
                    } else {
                        let mut values: Vec<f64> = sheet
                            .rows
                            .iter()
                            .flat_map(|row| &row.cells)
                            .filter(|cell| {
                                ranges.iter().any(|range| range.contains(cell.reference))
                            })
                            .filter_map(|cell| match cell.value {
                                CellValue::Number(number) if number.is_finite() => Some(number),
                                _ => None,
                            })
                            .collect();
                        values.sort_by(f64::total_cmp);
                        samples.push((ranges, values));
                        samples.len() - 1
                    };
                    PreparedVisual::new(rule, &samples[index].1)
                });
                PreparedRule {
                    ranges,
                    rule,
                    visual,
                    ranked: Ranked::new(rule, ranges, sheet),
                    formula,
                    formula_failed,
                }
            })
            .collect();
        Self { rules, styles }
    }

    pub fn issue(&self, rule: &ConditionalRule) -> Option<String> {
        support_issue(rule, self.styles).or_else(|| {
            let prepared = self
                .rules
                .iter()
                .find(|prepared| std::ptr::eq(prepared.rule, rule))?;
            if prepared.formula_failed {
                return Some("the rule's formula could not be evaluated".into());
            }
            prepared.visual.as_ref()?.as_ref().err().cloned()
        })
    }

    pub fn for_cell(&self, reference: CellRef, value: &CellValue) -> DifferentialStyle {
        self.for_cell_with_visual(reference, value).0
    }

    pub(crate) fn for_cell_with_visual(
        &self,
        reference: CellRef,
        value: &CellValue,
    ) -> (DifferentialStyle, VisualOutcome) {
        let mut result = DifferentialStyle::default();
        let mut visuals = VisualOutcome::default();
        self.each_match(reference, value, |_, prepared| {
            if let Some(Ok(visual)) = &prepared.visual {
                let outcome = visual.outcome(value);
                if result.fill.is_none() {
                    result.fill = outcome.fill.map(|color| jade_xlsx_reader::Fill {
                        pattern: Some("solid".into()),
                        foreground: Some(color),
                        background: None,
                        gradient: None,
                    });
                }
                if visuals.bar.is_none() {
                    visuals.bar = outcome.bar;
                }
                if visuals.icon.is_none() {
                    visuals.icon = outcome.icon;
                }
            }
            if let Some(style) = prepared
                .rule
                .differential_style_index
                .and_then(|index| self.styles.differential_styles.get(index as usize))
            {
                inherit_missing(&mut result, style);
            }
        });
        (result, visuals)
    }

    /// Calls `found` with each rule that applies to a cell holding `value`,
    /// by priority, and its place among the rules.
    fn each_match(
        &self,
        reference: CellRef,
        value: &CellValue,
        mut found: impl FnMut(usize, &PreparedRule),
    ) {
        for (position, prepared) in self.rules.iter().enumerate() {
            let rule = prepared.rule;
            if !prepared
                .ranges
                .iter()
                .any(|range| range.contains(reference))
            {
                continue;
            }
            let matching = match &prepared.visual {
                Some(Ok(_)) => {
                    Some(matches!(value,CellValue::Number(number) if number.is_finite()))
                }
                Some(Err(_)) => None,
                None if prepared.formula.is_some() => prepared
                    .formula
                    .as_ref()
                    .map(|found| found.matched.binary_search(&reference).is_ok()),
                None => match &prepared.ranked {
                    Some(ranked) if rule.issues.is_empty() => {
                        Some(matches_rule(rule, value).is_none() && ranked.matches(value))
                    }
                    _ => matches_rule(rule, value),
                },
            };
            match matching {
                Some(true) => {}
                None if rule.stop_if_true => break,
                _ => continue,
            }
            found(position, prepared);
            if rule.stop_if_true {
                break;
            }
        }
    }

    /// What the rules came to at every cell under one that reads past its own
    /// cell, and at every merge there, in the sheet's order.
    pub(crate) fn outcomes(&self, sheet: &Sheet, extent: (u32, u32)) -> RuleOutcomes {
        let mut ranges: Vec<CellRange> = self
            .rules
            .iter()
            .filter(|prepared| !reads_only_its_cell(prepared.rule))
            .flat_map(|prepared| prepared.ranges.iter().copied())
            .collect();
        ranges.sort_by_key(|range| (range.start, range.end));
        ranges.dedup();
        if ranges.is_empty() {
            return RuleOutcomes::default();
        }
        let under = |at: CellRef| ranges.iter().any(|range| range.contains(at));
        let at_cell = |at: CellRef, value: &CellValue| {
            let mut hasher = std::hash::DefaultHasher::new();
            self.each_match(at, value, |position, prepared| {
                position.hash(&mut hasher);
                if let Some(Ok(visual)) = &prepared.visual {
                    visual.outcome(value).hash(&mut hasher);
                }
            });
            (at, hasher.finish())
        };
        let cells = Some(
            sheet
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .map(|cell| (cell.reference, &cell.value))
                .chain(
                    sheet
                        .merges
                        .iter()
                        .map(|merge| (merge.start, &CellValue::Empty)),
                )
                .filter(|(at, _)| under(*at))
                .map(|(at, value)| at_cell(at, value))
                .collect(),
        );
        RuleOutcomes { cells, extent }
    }

    pub fn blank_rules(&self) -> Vec<BlankConditionalRule> {
        self.rules
            .iter()
            .filter_map(|prepared| {
                let ranges = prepared.ranges;
                let rule = prepared.rule;
                if let Some(found) = &prepared.formula {
                    if found.matched.is_empty() {
                        return None;
                    }
                    return Some(BlankConditionalRule {
                        ranges: found.evaluated.clone(),
                        style: rule
                            .differential_style_index
                            .and_then(|index| self.styles.differential_styles.get(index as usize))
                            .cloned()
                            .unwrap_or_default(),
                        stop_if_true: rule.stop_if_true,
                        cells: Some(found.matched.clone()),
                    });
                }
                let matches = matches_rule(rule, &CellValue::Empty);
                if matches == Some(false) || (matches.is_none() && !rule.stop_if_true) {
                    return None;
                }
                // A true stop rule without a style still prevents lower rules.
                let style = if matches.is_none() {
                    DifferentialStyle::default()
                } else {
                    rule.differential_style_index
                        .and_then(|index| self.styles.differential_styles.get(index as usize))
                        .cloned()
                        .unwrap_or_default()
                };
                Some(BlankConditionalRule {
                    ranges: ranges.to_vec(),
                    style,
                    stop_if_true: rule.stop_if_true,
                    cells: None,
                })
            })
            .collect()
    }
}

pub fn blank_style(rules: &[BlankConditionalRule], reference: CellRef) -> DifferentialStyle {
    let mut result = DifferentialStyle::default();
    for rule in rules {
        if !rule.applies_to(reference) {
            continue;
        }
        inherit_missing(&mut result, &rule.style);
        if rule.stop_if_true {
            break;
        }
    }
    result
}

fn inherit_missing(target: &mut DifferentialStyle, source: &DifferentialStyle) {
    macro_rules! inherit { ($($field:ident),*) => { $(if target.$field.is_none() { target.$field = source.$field.clone(); })* }; }
    inherit!(
        text_color,
        bold,
        italic,
        underline,
        strike,
        fill,
        left,
        right,
        top,
        bottom,
        number_format_code
    );
}

pub fn apply_font(style: &DifferentialStyle, font: &mut ResolvedFont) {
    if let Some(value) = style.bold {
        font.bold = value;
    }
    if let Some(value) = style.italic {
        font.italic = value;
    }
    if let Some(value) = style.underline {
        font.underline = value;
    }
    if let Some(value) = style.strike {
        font.strike = value;
    }
}

pub fn apply_border(style: &DifferentialStyle, border: &mut Border) {
    let resolve = |value: &DifferentialBorder| match value {
        DifferentialBorder::Clear => None,
        DifferentialBorder::Edge(edge) => Some(edge.clone()),
    };
    if let Some(value) = &style.left {
        border.left = resolve(value);
    }
    if let Some(value) = &style.right {
        border.right = resolve(value);
    }
    if let Some(value) = &style.top {
        border.top = resolve(value);
    }
    if let Some(value) = &style.bottom {
        border.bottom = resolve(value);
    }
}

pub fn conditional_fill(style: &DifferentialStyle) -> Option<Option<ResolvedFill>> {
    style.fill.as_ref().map(|fill| {
        let pattern = fill.pattern.as_deref().unwrap_or("solid");
        if pattern == "none" {
            None
        } else {
            Some(ResolvedFill {
                pattern: pattern.to_string(),
                foreground: fill.foreground.or(fill.background),
                background: fill.background,
                gradient: None,
            })
        }
    })
}

/// None means unsupported, rather than a false evaluation of a known rule.
pub fn matches_rule(rule: &ConditionalRule, value: &CellValue) -> Option<bool> {
    if !rule.issues.is_empty() {
        return None;
    }
    let blank = matches!(value, CellValue::Empty)
        || matches!(value, CellValue::Text(text) if text.trim_matches(' ').is_empty());
    if matches!(
        rule.rule_type.as_str(),
        "colorScale" | "dataBar" | "iconSet"
    ) {
        if rule.visual.is_none() || crate::visual_format::issue(rule).is_some() {
            return None;
        }
        return Some(matches!(value,CellValue::Number(number) if number.is_finite()));
    }
    match rule.rule_type.as_str() {
        "containsBlanks" => Some(blank),
        "notContainsBlanks" => Some(!blank),
        "containsErrors" => Some(matches!(value, CellValue::Error(_))),
        "notContainsErrors" => Some(!matches!(value, CellValue::Error(_))),
        // Ranked against the rest of the range, which `ConditionalStyles`
        // knows: here, only that a blank is never in it.
        "top10" | "aboveAverage" | "duplicateValues" | "uniqueValues" => {
            if blank {
                Some(false)
            } else {
                None
            }
        }
        "containsText" | "notContainsText" | "beginsWith" | "endsWith" => {
            let needle = rule.text.as_ref()?.to_lowercase();
            let text = crate::number_format::format_value(
                value,
                None,
                jade_xlsx_reader::DateSystem::Nineteen00,
            )
            .text
            .to_lowercase();
            Some(match rule.rule_type.as_str() {
                "containsText" => wildcard_search(&needle, &text),
                "notContainsText" => !wildcard_search(&needle, &text),
                "beginsWith" => text.starts_with(&needle),
                _ => text.ends_with(&needle),
            })
        }
        "cellIs" => {
            let first = literal(rule.formulas.first()?)?;
            let comparison = compare(value, &first);
            Some(match rule.operator.as_deref()? {
                "equal" => comparison == Some(Ordering::Equal),
                "notEqual" => comparison.is_some_and(|order| order != Ordering::Equal),
                "greaterThan" => comparison == Some(Ordering::Greater),
                "greaterThanOrEqual" => comparison.is_some_and(|order| order != Ordering::Less),
                "lessThan" => comparison == Some(Ordering::Less),
                "lessThanOrEqual" => comparison.is_some_and(|order| order != Ordering::Greater),
                "between" | "notBetween" => {
                    let second = literal(rule.formulas.get(1)?)?;
                    let high = compare(value, &second);
                    let between = comparison.is_some_and(|order| order != Ordering::Less)
                        && high.is_some_and(|order| order != Ordering::Greater);
                    if rule.operator.as_deref() == Some("notBetween") {
                        comparison.is_some() && high.is_some() && !between
                    } else {
                        between
                    }
                }
                _ => return None,
            })
        }
        _ => None,
    }
}

fn wildcard_search(pattern: &str, text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let mut matches = vec![true; text.len() + 1];
    let mut chars = pattern.chars();
    while let Some(character) = chars.next() {
        let escaped = character == '~';
        let character = if escaped {
            chars.next().unwrap_or('~')
        } else {
            character
        };
        let mut next = vec![false; text.len() + 1];
        if character == '*' && !escaped {
            next[0] = matches[0];
            for i in 1..=text.len() {
                next[i] = matches[i] || next[i - 1];
            }
        } else {
            for i in 1..=text.len() {
                next[i] =
                    matches[i - 1] && ((character == '?' && !escaped) || text[i - 1] == character);
            }
        }
        matches = next;
    }
    matches.into_iter().any(|value| value)
}

pub fn support_issue(rule: &ConditionalRule, styles: &StyleTable) -> Option<String> {
    if !rule.issues.is_empty() {
        return Some(rule.issues.join(", "));
    }
    if let Some(issue) = crate::visual_format::issue(rule) {
        return Some(issue);
    }
    if matches_rule(rule, &CellValue::Empty).is_none() && !is_formula_rule(rule) {
        return Some("rule type, operator, or formula operands are not supported".into());
    }
    if let Some(index) = rule.differential_style_index {
        let Some(style) = styles.differential_styles.get(index as usize) else {
            return Some("differential style index is missing".into());
        };
        if !style.unsupported_properties.is_empty() {
            return Some(format!(
                "unsupported differential properties: {}",
                style.unsupported_properties.join(", ")
            ));
        }
    }
    None
}

fn literal(formula: &str) -> Option<CellValue> {
    let formula = formula.trim().strip_prefix('=').unwrap_or(formula.trim());
    if let Ok(number) = formula.parse::<f64>() {
        return number.is_finite().then_some(CellValue::Number(number));
    }
    if formula.eq_ignore_ascii_case("TRUE") {
        return Some(CellValue::Bool(true));
    }
    if formula.eq_ignore_ascii_case("FALSE") {
        return Some(CellValue::Bool(false));
    }
    let text = formula.strip_prefix('"')?.strip_suffix('"')?;
    // Doubled quotes are the only escape in an Excel string literal.
    let mut decoded = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '"' && chars.next() != Some('"') {
            return None;
        }
        decoded.push(c);
    }
    Some(CellValue::Text(decoded))
}

fn compare(value: &CellValue, operand: &CellValue) -> Option<Ordering> {
    match (value, operand) {
        (CellValue::Number(value), CellValue::Number(operand)) => value.partial_cmp(operand),
        (CellValue::Empty, CellValue::Number(operand)) => 0.0f64.partial_cmp(operand),
        (CellValue::Empty, CellValue::Text(operand)) => {
            Some(String::new().cmp(&operand.to_lowercase()))
        }
        (CellValue::Text(value), CellValue::Text(operand)) => {
            Some(value.to_lowercase().cmp(&operand.to_lowercase()))
        }
        (CellValue::Bool(value), CellValue::Bool(operand)) => Some(value.cmp(operand)),
        _ => None,
    }
}
