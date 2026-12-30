//! Word's automatic hyphenation (`w:autoHyphenation`), applied to lines the
//! wrapper has already broken at word boundaries.
//!
//! Word hyphenates the word that starts a line when the line before it would
//! otherwise leave at least the hyphenation zone empty at its end: it keeps as
//! much of the word as fits there, at a point the hyphenation patterns allow,
//! and ends the line with a hyphen. The rest of the paragraph then flows up
//! a word at a time, and the next line is considered in turn. No more than
//! `w:consecutiveHyphenLimit` lines in a row end in a hyphen, and with
//! `w:doNotHyphenateCaps` a word in capitals is left whole.

use super::{
    classify_script, detach_leading_cluster, detach_trailing_cluster, is_justified_alignment,
    justified_word_space_shrink_capacity, prepend_cluster_to_line_preserving_rules, InlineCluster,
    InlineClusterKind, LineBreakKind, LineHyphen, LineWrapContext, ParagraphHyphenation,
    ParagraphStyle, TextSegment, WrappedLine, WRAP_FIT_TOLERANCE_PX,
};

/// An authored soft hyphen is a preferred break within a word when its
/// visible dash fits on the line.
pub(super) fn show_discretionary_hyphens<C: LineWrapContext>(
    ctx: &C,
    lines: &mut Vec<WrappedLine>,
    paragraph_style: &ParagraphStyle,
    base_available: f64,
) -> Result<(), C::Error> {
    if paragraph_style.bidi || !paragraph_style.float_line_segments.is_empty() {
        return Ok(());
    }
    let available = |index, line: &WrappedLine| {
        paragraph_style.available_width_for_wrapped_line(base_available, index, line)
    };
    let word_mac = paragraph_style.word_platform == crate::line_metrics::WordLayoutPlatform::Mac;
    let mut index = 0;
    while index + 1 < lines.len() {
        if let Some((candidate, width, fits_current_line)) = discretionary_break(
            ctx,
            &lines[index],
            &lines[index + 1],
            available(index, &lines[index]),
        )? {
            if !fits_current_line {
                if word_mac && index == 0 && paragraph_style.first_line_indent < 0.0 {
                    move_word_after_unfittable_discretionary_hyphen(
                        lines, candidate, width, &available,
                    );
                }
                index += 1;
                continue;
            }
            let trailing = &lines[index].clusters[candidate + 1..];
            if trailing.is_empty() {
                mark_hyphen(&mut lines[index], width);
            } else {
                let next = &lines[index + 1];
                let next_width = trailing
                    .iter()
                    .chain(&next.clusters)
                    .map(|c| c.width)
                    .sum::<f64>();
                let fits = next_width <= available(index + 1, next) + WRAP_FIT_TOLERANCE_PX
                    && next
                        .clusters
                        .iter()
                        .all(|c| c.kind == InlineClusterKind::Grapheme);
                let can_reflow = !fits && word_mac && has_plain_latin_lines(&lines[index + 1..]);
                if fits || can_reflow || has_word_continuation(&lines[index + 1..]) {
                    let (head, tail) = lines.split_at_mut(index + 1);
                    move_discretionary_suffix(&mut head[index], &mut tail[0], candidate + 1);
                    mark_hyphen(&mut head[index], width);
                    if !fits {
                        refit_word_continuation(lines, index + 1, &available, can_reflow);
                        if can_reflow {
                            reflow_after(lines, index + 1, &available);
                        }
                    }
                }
            }
        }
        index += 1;
    }
    Ok(())
}

/// Word for Windows ends a line of Western text at an authored soft hyphen
/// only where its dash still fits. A word that offers no such place goes to
/// the line's last other break, and what a line can then no longer hold
/// moves down, line by line.
pub(super) fn show_windows_discretionary_hyphens<C: LineWrapContext>(
    ctx: &C,
    lines: &mut Vec<WrappedLine>,
    paragraph_style: &ParagraphStyle,
    base_available: f64,
) -> Result<(), C::Error> {
    let fit = |index, line: &WrappedLine| {
        paragraph_style.available_width_for_wrapped_line(base_available, index, line)
            + WRAP_FIT_TOLERANCE_PX
    };
    let hangs = |cluster: &InlineCluster| cluster.is_whitespace && !cluster.joins_word;
    let ends_line = |cluster: &InlineCluster| {
        cluster.kind != InlineClusterKind::Grapheme || hangs(cluster) || cluster.ends_word
    };
    // A soft hyphen typed as text joins its word like a non-breaking hyphen.
    let is_soft = |cluster: &InlineCluster| cluster.text == "\u{ad}" && !cluster.joins_word;
    let mut received = false;
    let mut index = 0;
    while index < lines.len() {
        let was_received = std::mem::take(&mut received);
        if was_received {
            let line = &lines[index];
            let limit = fit(index, line);
            let mut used = 0.0;
            let fitting = line
                .clusters
                .iter()
                .take_while(|cluster| {
                    used += cluster.width;
                    used <= limit
                })
                .count()
                .max(1);
            let keep = fitting
                + line
                    .clusters
                    .iter()
                    .skip(fitting)
                    .take_while(|cluster| hangs(cluster))
                    .count();
            if keep < line.clusters.len() {
                move_suffix_to_next_line(lines, index, keep);
                received = true;
            }
        }
        if index + 1 == lines.len() || lines[index].break_kind != LineBreakKind::Soft {
            index += 1;
            continue;
        }
        let line = &lines[index];
        let splits_word = line.clusters.last().is_some_and(|last| !ends_line(last))
            && lines[index + 1]
                .clusters
                .first()
                .is_some_and(|first| first.kind == InlineClusterKind::Grapheme && !hangs(first));
        if splits_word {
            let word_start = line
                .clusters
                .iter()
                .rposition(ends_line)
                .map_or(0, |position| position + 1);
            let limit = fit(index, line);
            let mut prefix: f64 = line.clusters.iter().map(|cluster| cluster.width).sum();
            let mut has_soft = false;
            let mut shown = None;
            for position in (word_start..line.clusters.len()).rev() {
                let cluster = &line.clusters[position];
                if is_soft(cluster) && position > word_start {
                    has_soft = true;
                    let properties = segment_of(line, cluster.start)
                        .and_then(|segment| segment.properties.as_deref());
                    let width = measure_hyphen(ctx, properties)?;
                    if prefix + width <= limit {
                        shown = Some((position, width));
                        break;
                    }
                }
                prefix -= cluster.width;
            }
            let keep = match shown {
                Some((position, _)) => Some(position + 1),
                None if (has_soft || was_received) && word_start > 0 => Some(word_start),
                None => None,
            };
            if let Some(keep) = keep {
                if keep < lines[index].clusters.len() {
                    let (head, tail) = lines.split_at_mut(index + 1);
                    move_discretionary_suffix(&mut head[index], &mut tail[0], keep);
                    received = true;
                }
                if let Some((_, width)) = shown {
                    mark_hyphen(&mut lines[index], width);
                }
            }
        }
        index += 1;
    }
    Ok(())
}

/// Moves the clusters from `keep` on to the next line, which a line ending
/// the paragraph or at an explicit break gets first.
fn move_suffix_to_next_line(lines: &mut Vec<WrappedLine>, index: usize, keep: usize) {
    if lines[index].break_kind != LineBreakKind::Soft || index + 1 == lines.len() {
        let line = &mut lines[index];
        let next = WrappedLine {
            segments: Vec::new(),
            break_kind: std::mem::replace(&mut line.break_kind, LineBreakKind::Soft),
            break_range: line.break_range.take(),
            break_properties: line.break_properties.take(),
            leaders: Vec::new(),
            tab_stops: Vec::new(),
            clusters: Vec::new(),
            hyphen: None,
        };
        lines.insert(index + 1, next);
    }
    let (head, tail) = lines.split_at_mut(index + 1);
    move_discretionary_suffix(&mut head[index], &mut tail[0], keep);
}

fn discretionary_break<C: LineWrapContext>(
    ctx: &C,
    line: &WrappedLine,
    next: &WrappedLine,
    available: f64,
) -> Result<Option<(usize, f64, bool)>, C::Error> {
    if line.break_kind != LineBreakKind::Soft
        || !next
            .clusters
            .first()
            .is_some_and(|cluster| is_word_letter(&cluster.text))
    {
        return Ok(None);
    }
    let Some(candidate) = line
        .clusters
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, cluster)| {
            cluster.text.as_str() == "\u{ad}" || is_word_letter(&cluster.text)
        })
        .find_map(|(index, cluster)| {
            (cluster.text.as_str() == "\u{ad}"
                && !segment_of(line, cluster.start)
                    .and_then(|segment| segment.properties.as_deref())
                    .is_some_and(|properties| properties.literal_soft_hyphen))
            .then_some(index)
        })
    else {
        return Ok(None);
    };
    if candidate == 0 || !is_word_letter(&line.clusters[candidate - 1].text) {
        return Ok(None);
    }
    let properties = segment_of(line, line.clusters[candidate].start)
        .and_then(|segment| segment.properties.as_deref());
    let width = measure_hyphen(ctx, properties)?;
    let used = line.clusters[..=candidate]
        .iter()
        .map(|cluster| cluster.width)
        .sum::<f64>();
    Ok(Some((
        candidate,
        width,
        used + width <= available + WRAP_FIT_TOLERANCE_PX,
    )))
}

/// When the hanging first line cannot fit the authored dash, Word tries the
/// discretionary prefix at the start of the indented continuation line.
fn move_word_after_unfittable_discretionary_hyphen(
    lines: &mut Vec<WrappedLine>,
    candidate: usize,
    hyphen_width: f64,
    available: &impl Fn(usize, &WrappedLine) -> f64,
) {
    let line = &lines[0];
    let Some(start) = line.clusters[..candidate]
        .iter()
        .rposition(|cluster| !is_word_letter(&cluster.text))
        .filter(|&index| index > 0 && line.clusters[index].is_whitespace)
        .map(|index| index + 1)
    else {
        return;
    };
    let prefix_width = line.clusters[start..=candidate]
        .iter()
        .map(|cluster| cluster.width)
        .sum::<f64>();
    if prefix_width + hyphen_width > available(1, &lines[1]) + WRAP_FIT_TOLERANCE_PX
        || !has_plain_latin_lines(&lines[1..])
    {
        return;
    }
    let (head, tail) = lines.split_at_mut(1);
    move_discretionary_suffix(&mut head[0], &mut tail[0], start);
    refit_word_continuation(lines, 1, available, true);
}

fn has_word_continuation(lines: &[WrappedLine]) -> bool {
    for line in lines {
        if !line.clusters.iter().all(|cluster| {
            cluster.kind == InlineClusterKind::Grapheme && is_word_letter(&cluster.text)
        }) {
            return false;
        }
        if line.break_kind != LineBreakKind::Soft {
            return true;
        }
    }
    false
}

fn has_plain_latin_lines(lines: &[WrappedLine]) -> bool {
    for line in lines {
        if line.hyphen.is_some()
            || !line.clusters.iter().all(|cluster| {
                cluster.kind == InlineClusterKind::Grapheme
                    && (cluster.is_whitespace
                        || is_word_letter(&cluster.text)
                        || cluster.text.chars().all(|ch| ch.is_ascii_punctuation()))
            })
        {
            return false;
        }
        if line.break_kind != LineBreakKind::Soft {
            return true;
        }
    }
    false
}

fn move_discretionary_suffix(line: &mut WrappedLine, next: &mut WrappedLine, keep: usize) {
    while line.clusters.len() > keep {
        let Some((cluster, segment)) = detach_trailing_cluster(line) else {
            break;
        };
        prepend_cluster_to_line_preserving_rules(next, cluster, segment);
    }
}

/// Rewrap the rest of a word when the authored break shortened its previous line.
fn refit_word_continuation(
    lines: &mut Vec<WrappedLine>,
    start: usize,
    available: &impl Fn(usize, &WrappedLine) -> f64,
    preserve_words: bool,
) {
    let mut index = start;
    loop {
        let mut used = 0.0;
        let line_available = available(index, &lines[index]);
        let mut keep = lines[index]
            .clusters
            .iter()
            .take_while(|cluster| {
                used += cluster.width;
                used <= line_available + WRAP_FIT_TOLERANCE_PX
            })
            .count()
            .max(1);
        if preserve_words {
            keep += lines[index]
                .clusters
                .iter()
                .skip(keep)
                .take_while(|cluster| cluster.text == " ")
                .count();
        }
        if keep >= lines[index].clusters.len() {
            break;
        }
        if preserve_words
            && is_word_letter(&lines[index].clusters[keep - 1].text)
            && is_word_letter(&lines[index].clusters[keep].text)
        {
            if let Some(separator) = lines[index].clusters[..keep]
                .iter()
                .rposition(|cluster| cluster.is_whitespace)
                .filter(|position| *position > 0)
            {
                keep = separator + 1;
            }
        }
        if lines[index].break_kind != LineBreakKind::Soft {
            let line = &mut lines[index];
            let next = WrappedLine {
                segments: Vec::new(),
                break_kind: std::mem::replace(&mut line.break_kind, LineBreakKind::Soft),
                break_range: line.break_range.take(),
                break_properties: line.break_properties.take(),
                leaders: Vec::new(),
                tab_stops: Vec::new(),
                clusters: Vec::new(),
                hyphen: None,
            };
            lines.insert(index + 1, next);
        }
        let (head, tail) = lines.split_at_mut(index + 1);
        move_discretionary_suffix(&mut head[index], &mut tail[0], keep);
        index += 1;
    }
}

/// Hyphenates and reflows lines in eligible paragraphs with automatic
/// hyphenation enabled.
pub(super) fn hyphenate_lines<C: LineWrapContext>(
    ctx: &C,
    lines: &mut Vec<WrappedLine>,
    paragraph_style: &ParagraphStyle,
    base_available: f64,
) -> Result<(), C::Error> {
    let Some(mut settings) = paragraph_style.hyphenation else {
        return Ok(());
    };
    // Word for Windows 16.0.19127.20936 ignores the zone from compatibility
    // mode 15 on: 0, 18, 36 and 72pt end the same lines.
    if paragraph_style.word_platform == crate::line_metrics::WordLayoutPlatform::Windows
        && paragraph_style
            .east_asian_rules
            .compatibility_mode
            .is_some_and(|mode| mode >= 15)
    {
        settings.zone_px = 0.0;
    }
    if lines.len() < 2 || !paragraph_style.float_line_segments.is_empty() || paragraph_style.bidi {
        return Ok(());
    }
    let available = |index, line: &WrappedLine| {
        paragraph_style
            .available_width_for_wrapped_line(base_available, index, line)
            .max(1.0)
    };

    let mut index = 0;
    while index + 1 < lines.len() {
        let consecutive = lines[..index]
            .iter()
            .rev()
            .take_while(|line| line.hyphen.is_some())
            .count();
        let limited = settings
            .consecutive_limit
            .is_some_and(|limit| consecutive >= limit);
        if !limited && hyphenate_at_wrap(ctx, lines, index, &available, settings, paragraph_style)?
        {
            reflow_after(lines, index + 1, &available);
        }
        index += 1;
    }
    Ok(())
}

// Keep dictionary work outside the regular wrapping path.
#[inline(never)]
fn hyphenate_at_wrap<C: LineWrapContext>(
    ctx: &C,
    lines: &mut Vec<WrappedLine>,
    index: usize,
    available: &impl Fn(usize, &WrappedLine) -> f64,
    settings: ParagraphHyphenation,
    paragraph_style: &ParagraphStyle,
) -> Result<bool, C::Error> {
    let width = available(index, &lines[index]);
    if hyphenate_line_end(
        ctx,
        lines,
        index,
        width,
        settings.zone_px,
        settings.hyphenate_caps,
        paragraph_style,
    )? {
        return Ok(true);
    }
    if paragraph_style.word_platform == crate::line_metrics::WordLayoutPlatform::Mac
        && (hyphenate_split_word(
            ctx,
            lines,
            index,
            width,
            settings.zone_px,
            settings.hyphenate_caps,
        )? || hyphenate_emergency_break(ctx, lines, index, width, settings)?)
    {
        refit_word_continuation(lines, index + 1, available, true);
        return Ok(true);
    }
    Ok(false)
}

/// Relative cost of changing the word spaces on a justified Windows line.
/// Stretch can use twice the space available to contraction. Sweeping the
/// width one twip at a time with Arial, Calibri and Times New Roman gives
/// a cubic spacing penalty, squared after a small base cost. The constants
/// approximate the Windows proofing engine's break decisions.
fn windows_spacing_cost(change: f64, shrink: f64) -> f64 {
    let capacity = if change > 0.0 { 2.0 * shrink } else { shrink };
    let ratio = (1024.0 * change.abs() / capacity).round() / 1024.0;
    (ratio.powi(3) + 0.095).powi(2)
}

/// Hyphenates the word starting line `index + 1` onto the end of line
/// `index`, when Word would. Returns whether it did.
fn hyphenate_line_end<C: LineWrapContext>(
    ctx: &C,
    lines: &mut [WrappedLine],
    index: usize,
    available: f64,
    zone_px: f64,
    hyphenate_caps: bool,
    paragraph_style: &ParagraphStyle,
) -> Result<bool, C::Error> {
    let mac = paragraph_style.word_platform == crate::line_metrics::WordLayoutPlatform::Mac;
    let (head, tail) = lines.split_at_mut(index + 1);
    let line = &mut head[index];
    let next = &mut tail[0];
    if line.break_kind != LineBreakKind::Soft
        || line.hyphen.is_some()
        || next.hyphen.is_some()
        || !line
            .clusters
            .last()
            .is_some_and(|cluster| cluster.is_whitespace)
    {
        return Ok(false);
    }
    // The word: the letters starting the next line, ending there.
    let letters = next
        .clusters
        .iter()
        .take_while(|cluster| {
            cluster.kind == InlineClusterKind::Grapheme && is_word_letter(&cluster.text)
        })
        .count();
    if letters == 0
        || (letters == next.clusters.len() && next.break_kind == LineBreakKind::Soft)
        || next.clusters.get(letters).is_some_and(|cluster| {
            // `don't`, `e-mail`, `x86`: not a plain word.
            matches!(cluster.text.as_str(), "'" | "’" | "-" | "_")
                || cluster.text.chars().all(|ch| ch.is_ascii_digit())
        })
    {
        return Ok(false);
    }
    let width =
        |clusters: &[InlineCluster]| clusters.iter().map(|cluster| cluster.width).sum::<f64>();
    let trailing_space: f64 = line
        .clusters
        .iter()
        .rev()
        .take_while(|cluster| cluster.is_whitespace)
        .map(|cluster| cluster.width)
        .sum();
    let used = width(&line.clusters);
    if available - (used - trailing_space) < zone_px {
        return Ok(false);
    }
    let word: String = next.clusters[..letters]
        .iter()
        .map(|cluster| cluster.text.as_str())
        .collect();
    if !hyphenate_caps && word.chars().all(|ch| ch.is_uppercase()) {
        return Ok(false);
    }
    let segment = segment_of(next, next.clusters[0].start);
    let properties = segment.and_then(|segment| segment.properties.clone());
    let language = properties
        .as_deref()
        .and_then(|properties| properties.language.as_deref());
    let points = if mac {
        crate::hyphenation::word_mac_hyphenation_points(&word, language)
    } else {
        crate::hyphenation::word_windows_hyphenation_points(
            &word,
            language,
            super::is_before_word_2013_layout(paragraph_style),
        )
    };
    if points.is_empty() {
        return Ok(false);
    }
    let hyphen = measure_hyphen(ctx, properties.as_deref())?;
    // A prefix can also contract the space immediately before it. When
    // the whole word moves, that trailing space is outside the line.
    let justified = is_justified_alignment(&paragraph_style.alignment);
    let narrowing = if justified {
        let mut clusters = line.clusters.clone();
        clusters.push(next.clusters[0].clone());
        justified_word_space_shrink_capacity(&clusters, paragraph_style)
    } else {
        0.0
    };
    let room = available - used;
    let fits = |kept: usize| {
        let change = room - width(&next.clusters[..kept]) - hyphen;
        (change + narrowing >= -WRAP_FIT_TOLERANCE_PX).then_some(change)
    };
    let mut candidates = points
        .iter()
        .rev()
        .copied()
        .filter_map(|kept| Some((kept, fits(kept)?)));
    let earlier = if !mac && narrowing > 0.0 && !super::is_before_word_2013_layout(paragraph_style)
    {
        justified_word_space_shrink_capacity(&line.clusters, paragraph_style)
    } else {
        0.0
    };
    let kept = if earlier > 0.0 {
        // In Word 2013 layout, a shorter prefix can preserve more natural
        // spacing, and a small amount of stretch can avoid the hyphen.
        const HYPHEN_COST: f64 = 1.0312;
        let normal = windows_spacing_cost((room + trailing_space).max(0.0), earlier);
        candidates
            .map(|(kept, change)| (kept, windows_spacing_cost(change, narrowing)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, cost)| cost + HYPHEN_COST <= normal)
            .map(|(kept, _)| kept)
    } else {
        candidates.next().map(|(kept, _)| kept)
    };
    let Some(kept) = kept else {
        return Ok(false);
    };
    for _ in 0..kept {
        let Some((cluster, segment)) = detach_leading_cluster(next) else {
            return Ok(false);
        };
        append_preserving_rules(line, cluster, segment);
    }
    mark_hyphen(line, hyphen);
    Ok(true)
}

/// Finds a Mac dictionary break in a word already split across soft wraps.
#[inline(never)]
fn hyphenate_split_word<C: LineWrapContext>(
    ctx: &C,
    lines: &mut [WrappedLine],
    index: usize,
    available: f64,
    zone_px: f64,
    hyphenate_caps: bool,
) -> Result<bool, C::Error> {
    let (head, tail) = lines.split_at_mut(index + 1);
    let line = &mut head[index];
    let next = &tail[0];
    let is_word_cluster = |cluster: &InlineCluster| {
        cluster.kind == InlineClusterKind::Grapheme && is_word_letter(&cluster.text)
    };
    if line.break_kind != LineBreakKind::Soft
        || line.hyphen.is_some()
        || next.hyphen.is_some()
        || !line
            .clusters
            .last()
            .is_some_and(|cluster| cluster.is_whitespace)
    {
        return Ok(false);
    }
    if next.break_kind != LineBreakKind::Soft
        || next.clusters.is_empty()
        || !next.clusters.iter().all(is_word_cluster)
    {
        return Ok(false);
    }
    let first_line_letters = next.clusters.len();
    let mut word: String = next
        .clusters
        .iter()
        .map(|cluster| cluster.text.as_str())
        .collect();
    for following in &tail[1..] {
        if following.hyphen.is_some() {
            return Ok(false);
        }
        let letters = following
            .clusters
            .iter()
            .take_while(|cluster| is_word_cluster(cluster))
            .count();
        word.extend(
            following.clusters[..letters]
                .iter()
                .map(|cluster| cluster.text.as_str()),
        );
        if let Some(cluster) = following.clusters.get(letters) {
            // Apostrophes, hyphens and digits can be part of the same word.
            if matches!(cluster.text.as_str(), "'" | "’" | "-" | "_")
                || cluster.text.chars().all(|ch| ch.is_ascii_digit())
            {
                return Ok(false);
            }
            break;
        }
        if following.break_kind != LineBreakKind::Soft {
            break;
        }
        if letters == 0 {
            return Ok(false);
        }
    }
    let width =
        |clusters: &[InlineCluster]| clusters.iter().map(|cluster| cluster.width).sum::<f64>();
    let trailing_space: f64 = line
        .clusters
        .iter()
        .rev()
        .take_while(|cluster| cluster.is_whitespace)
        .map(|cluster| cluster.width)
        .sum();
    let used = width(&line.clusters);
    if available - (used - trailing_space) < zone_px {
        return Ok(false);
    }
    if !hyphenate_caps && word.chars().all(|ch| ch.is_uppercase()) {
        return Ok(false);
    }
    let segment = segment_of(next, next.clusters[0].start);
    let properties = segment.and_then(|segment| segment.properties.clone());
    let language = properties
        .as_deref()
        .and_then(|properties| properties.language.as_deref());
    let points = crate::hyphenation::word_mac_hyphenation_points(&word, language);
    if points.is_empty() {
        return Ok(false);
    }
    let hyphen = measure_hyphen(ctx, properties.as_deref())?;
    let room = available - used;
    let Some(kept) = points.iter().rev().copied().find(|&kept| {
        // Word advances to this break once the prefix and the next
        // letter fit, while still leaving room for the painted hyphen.
        kept < first_line_letters
            && width(&next.clusters[..kept]) + hyphen.max(next.clusters[kept].width)
                <= room + WRAP_FIT_TOLERANCE_PX
    }) else {
        return Ok(false);
    };
    let next = &mut tail[0];
    for _ in 0..kept {
        let Some((cluster, segment)) = detach_leading_cluster(next) else {
            return Ok(false);
        };
        append_preserving_rules(line, cluster, segment);
    }
    mark_hyphen(line, hyphen);
    Ok(true)
}

/// Use a dictionary break when emergency wrapping has already split a word.
fn hyphenate_emergency_break<C: LineWrapContext>(
    ctx: &C,
    lines: &mut [WrappedLine],
    index: usize,
    available: f64,
    settings: ParagraphHyphenation,
) -> Result<bool, C::Error> {
    let (head, tail) = lines.split_at_mut(index + 1);
    let line = &mut head[index];
    let is_letter = |cluster: &InlineCluster| {
        cluster.kind == InlineClusterKind::Grapheme && is_word_letter(&cluster.text)
    };
    if line.break_kind != LineBreakKind::Soft
        || line.hyphen.is_some()
        || tail[0].hyphen.is_some()
        || !tail[0].clusters.first().is_some_and(is_letter)
    {
        return Ok(false);
    }
    let left = line
        .clusters
        .iter()
        .rev()
        .take_while(|cluster| is_letter(cluster))
        .count();
    if left == 0 {
        return Ok(false);
    }
    let start = line.clusters.len() - left;
    if start > 0 && has_word_connector(&line.clusters[start - 1]) {
        return Ok(false);
    }
    let mut first_line_letters = 0;
    let used: f64 = line.clusters[..start]
        .iter()
        .map(|cluster| cluster.width)
        .sum();
    if available - used < settings.zone_px {
        return Ok(false);
    }
    let mut word: String = line.clusters[start..]
        .iter()
        .map(|cluster| cluster.text.as_str())
        .collect();
    let mut word_end = line.clusters[start + left - 1].end;
    for (offset, following) in tail.iter().enumerate() {
        if following.hyphen.is_some() {
            return Ok(false);
        }
        let mut letters = 0;
        for cluster in &following.clusters {
            if cluster.start != word_end || !is_letter(cluster) {
                break;
            }
            word.push_str(&cluster.text);
            word_end = cluster.end;
            letters += 1;
        }
        if offset == 0 {
            if letters == 0 {
                return Ok(false);
            }
            first_line_letters = letters;
        }
        if let Some(cluster) = following.clusters.get(letters) {
            if has_word_connector(cluster) {
                return Ok(false);
            }
            break;
        }
        if following.break_kind != LineBreakKind::Soft {
            break;
        }
    }
    if !settings.hyphenate_caps && word.chars().all(char::is_uppercase) {
        return Ok(false);
    }
    let properties = segment_of(line, line.clusters[start].start)
        .and_then(|segment| segment.properties.as_deref());
    let language = properties.and_then(|properties| properties.language.as_deref());
    let points = crate::hyphenation::word_mac_hyphenation_points(&word, language);
    if points.is_empty() {
        return Ok(false);
    }
    let hyphen = measure_hyphen(ctx, properties)?;
    let advances = line.clusters[start..]
        .iter()
        .chain(&tail[0].clusters[..first_line_letters])
        .map(|cluster| cluster.width);
    let fit = advances
        .scan(used, |width, advance| {
            *width += advance;
            Some(*width)
        })
        .take_while(|width| *width + hyphen <= available + WRAP_FIT_TOLERANCE_PX)
        .count();
    let Some(kept) = points
        .into_iter()
        .rev()
        .find(|&point| point <= fit && point < left + first_line_letters)
    else {
        return Ok(false);
    };
    let next = &mut tail[0];
    if kept < left {
        move_discretionary_suffix(line, next, start + kept);
    }
    for _ in left..kept {
        let Some((cluster, segment)) = detach_leading_cluster(next) else {
            return Ok(false);
        };
        append_preserving_rules(line, cluster, segment);
    }
    mark_hyphen(line, hyphen);
    Ok(true)
}

fn has_word_connector(cluster: &InlineCluster) -> bool {
    matches!(cluster.text.as_str(), "'" | "’" | "-" | "‑" | "_")
        || cluster.text.chars().all(|ch| ch.is_ascii_digit())
}

fn measure_hyphen<C: LineWrapContext>(
    ctx: &C,
    properties: Option<&super::RunProperties>,
) -> Result<f64, C::Error> {
    let style = ctx.resolve_run_style(properties)?;
    Ok(ctx.measure_text_with_font_key(
        "-",
        &style.font_descriptor_latin_ascii,
        style.font_descriptor_latin_ascii_hash,
        style.font_descriptor_latin_ascii_id,
    )? * style.text_scale_x.max(0.01))
}

fn mark_hyphen(line: &mut WrappedLine, hyphen: f64) {
    if let Some(last) = line.clusters.last_mut() {
        last.width += hyphen;
        if let Some(layout) = last.layout.as_mut() {
            layout.glyph_box_width += hyphen;
        }
    }
    line.hyphen = Some(LineHyphen { width: hyphen });
}

/// A letter of a word the patterns can hyphenate: any Latin-script letter,
/// accented ones included (`ä`, `é`, `ñ`, `ĳ`).
fn is_word_letter(grapheme: &str) -> bool {
    classify_script(grapheme) == super::ScriptCategory::Latin
        && grapheme.chars().all(char::is_alphabetic)
}

/// The segment of `line` holding the byte at `offset`.
fn segment_of(line: &WrappedLine, offset: usize) -> Option<&TextSegment> {
    line.segments
        .iter()
        .find(|segment| segment.start <= offset && offset < segment.end)
}

/// Moves a cluster to the end of `line`, keeping its line-start and line-end
/// rules for the passes that follow.
fn append_preserving_rules(
    line: &mut WrappedLine,
    cluster: InlineCluster,
    mut segment: TextSegment,
) {
    line.clusters.push(cluster);
    segment.leading_width = 0.0;
    if let Some(last) = line.segments.last_mut() {
        if last.properties == segment.properties
            && last.revision == segment.revision
            && last.hyperlink == segment.hyperlink
            && last.end == segment.start
        {
            last.text.push_str(&segment.text);
            last.end = segment.end;
            return;
        }
    }
    line.segments.push(segment);
}

/// After line `from` lost the start of its first word to the line before,
/// lets every following line take up what now fits from the line after it,
/// a word (or an East Asian character with what may not be parted from it)
/// at a time. Empty lines left behind are dropped.
fn reflow_after(
    lines: &mut Vec<WrappedLine>,
    from: usize,
    available: &dyn Fn(usize, &WrappedLine) -> f64,
) {
    let mut index = from;
    while index + 1 < lines.len() {
        if lines[index].break_kind != LineBreakKind::Soft {
            index += 1;
            continue;
        }
        loop {
            if index + 1 >= lines.len() {
                break;
            }
            let (head, tail) = lines.split_at_mut(index + 1);
            let line = &mut head[index];
            let next = &mut tail[0];
            // Keep existing hyphen boundaries fixed when automatic hyphenation
            // reflows across a line that already has an authored break.
            if line.hyphen.is_some() || next.hyphen.is_some() {
                break;
            }
            // A tab's width depends on what precedes it on its line.
            if next
                .clusters
                .iter()
                .any(|cluster| cluster.kind != InlineClusterKind::Grapheme)
            {
                break;
            }
            let unit = leading_unit(&next.clusters);
            if unit == 0 {
                break;
            }
            let trailing_space: f64 = next.clusters[..unit]
                .iter()
                .rev()
                .take_while(|cluster| cluster.is_whitespace)
                .map(|cluster| cluster.width)
                .sum();
            let used: f64 = line.clusters.iter().map(|cluster| cluster.width).sum();
            let adding: f64 = next.clusters[..unit]
                .iter()
                .map(|cluster| cluster.width)
                .sum();
            if used + adding - trailing_space > available(index, line) + WRAP_FIT_TOLERANCE_PX {
                break;
            }
            for _ in 0..unit {
                let Some((cluster, segment)) = detach_leading_cluster(next) else {
                    return;
                };
                append_preserving_rules(line, cluster, segment);
            }
            if next.clusters.is_empty() {
                line.break_kind = next.break_kind;
                line.break_range = next.break_range;
                line.break_properties = next.break_properties.clone();
                line.leaders.append(&mut next.leaders);
                line.tab_stops.append(&mut next.tab_stops);
                lines.remove(index + 1);
                break;
            }
        }
        index += 1;
    }
}

/// How many clusters at the start of a line move up together: a Latin word
/// and the spaces after it, or one other character with any that may not
/// start a line after it.
fn leading_unit(clusters: &[InlineCluster]) -> usize {
    let mut end = clusters
        .iter()
        .take_while(|cluster| !cluster.is_whitespace && is_word_letter(&cluster.text))
        .count();
    if end == 0 {
        if clusters.first().is_none_or(|cluster| cluster.is_whitespace) {
            return 0;
        }
        end = 1;
    }
    // A word's own punctuation (`end.`, `it,`) and what may not start a line.
    while let Some(cluster) = clusters.get(end) {
        let attached = !cluster.is_whitespace
            && (cluster.forbid_line_start
                || (cluster.text.chars().all(|ch| ch.is_ascii_punctuation())
                    && clusters[end - 1].text.chars().all(char::is_alphanumeric)));
        if !attached {
            break;
        }
        end += 1;
    }
    while clusters
        .get(end)
        .is_some_and(|cluster| cluster.is_whitespace)
    {
        end += 1;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::super::{wrap_text_into_lines, ParagraphHyphenation, RunStyle};
    use super::*;
    use crate::font_resolver::ResolvedRunStyle;
    use jade_docx_reader::RunProperties;
    use std::rc::Rc;
    use unicode_segmentation::UnicodeSegmentation;

    /// Every grapheme 10px wide.
    struct Fixed(Rc<ResolvedRunStyle>);

    impl Fixed {
        fn new() -> Self {
            Self(Rc::new(ResolvedRunStyle::new(
                "12pt Test",
                "12pt Test",
                "12pt Test",
                "12pt Test",
                0.0,
                1.0,
                false,
                None,
            )))
        }
    }

    impl LineWrapContext for Fixed {
        type Error = ();
        fn resolve_run_style(
            &self,
            _properties: Option<&RunProperties>,
        ) -> Result<Rc<ResolvedRunStyle>, ()> {
            Ok(Rc::clone(&self.0))
        }
        fn measure_text(&self, text: &str, _font: &str) -> Result<f64, ()> {
            Ok(text
                .graphemes(true)
                .filter(|glyph| *glyph != "\u{ad}")
                .count() as f64
                * 10.0)
        }
    }

    fn lines(text: &str, width: f64, hyphenation: Option<ParagraphHyphenation>) -> Vec<String> {
        let style = ParagraphStyle {
            hyphenation,
            ..ParagraphStyle::default()
        };
        let run = RunStyle {
            start: 0,
            end: text.len(),
            properties: None,
            revision: None,
            hyperlink: None,
            inline_object: None,
        };
        wrap_text_into_lines(&Fixed::new(), text, &[run], 0.0, &style, 0, width)
            .unwrap()
            .iter()
            .map(|line| {
                let mut text: String = line
                    .segments
                    .iter()
                    .map(|segment| segment.text.as_str())
                    .collect();
                if line.hyphen.is_some() {
                    text.push('-');
                }
                text
            })
            .collect()
    }

    fn on(zone_px: f64) -> Option<ParagraphHyphenation> {
        Some(ParagraphHyphenation {
            zone_px,
            consecutive_limit: None,
            hyphenate_caps: true,
        })
    }

    #[test]
    fn the_word_after_a_short_line_is_hyphenated_and_the_rest_flows_up() {
        let text = "The quick hyphenation test text goes here";
        assert_eq!(
            lines(text, 150.0, None),
            ["The quick ", "hyphenation ", "test text goes ", "here"]
        );
        assert_eq!(
            lines(text, 150.0, on(20.0)),
            ["The quick hy-", "phenation test ", "text goes here"]
        );
    }

    #[test]
    fn windows_ignores_the_hyphenation_zone_from_compatibility_mode_15() {
        use crate::line_metrics::WordLayoutPlatform::{Mac, Windows};
        let text = "The quick hyphenation test text goes here";
        let first = |word_platform, compatibility_mode| {
            let style = ParagraphStyle {
                word_platform,
                hyphenation: on(70.0),
                east_asian_rules: crate::line_wrap::EastAsianLineBreakingRules {
                    compatibility_mode: Some(compatibility_mode),
                    ..Default::default()
                },
                ..ParagraphStyle::default()
            };
            let run = RunStyle {
                start: 0,
                end: text.len(),
                properties: None,
                revision: None,
                hyperlink: None,
                inline_object: None,
            };
            let lines =
                wrap_text_into_lines(&Fixed::new(), text, &[run], 0.0, &style, 0, 150.0).unwrap();
            lines[0].hyphen.is_some()
        };
        // 60px are left after "The quick", less than the zone.
        assert!(first(Windows, 15));
        assert!(!first(Windows, 14));
        assert!(!first(Mac, 15));
    }

    #[test]
    fn windows_soft_hyphen_breaks_where_its_dash_fits_or_the_word_moves() {
        let windows = |text: &str, width: f64| {
            let style = ParagraphStyle {
                word_platform: crate::line_metrics::WordLayoutPlatform::Windows,
                ..ParagraphStyle::default()
            };
            let run = RunStyle {
                start: 0,
                end: text.len(),
                properties: None,
                revision: None,
                hyperlink: None,
                inline_object: None,
            };
            wrap_text_into_lines(&Fixed::new(), text, &[run], 0.0, &style, 0, width)
                .unwrap()
                .iter()
                .map(|line| {
                    let mut text: String = line
                        .segments
                        .iter()
                        .map(|segment| segment.text.as_str())
                        .collect();
                    if line.hyphen.is_some() {
                        text.push('-');
                    }
                    text
                })
                .collect::<Vec<_>>()
        };
        // "b2" fits the first line but its dash does not: the line ends at
        // the soft hyphen before it. Digits belong to the word.
        assert_eq!(
            windows("s a1\u{ad}b2\u{ad}c3\u{ad}d4", 60.0),
            ["s a1\u{ad}-", "b2\u{ad}c3\u{ad}d4"]
        );
        // Each following line ends at its last soft hyphen that fits.
        assert_eq!(
            windows("x a1\u{ad}b2\u{ad}c3\u{ad}d4\u{ad}e5", 50.0),
            ["x a1\u{ad}-", "b2\u{ad}c3\u{ad}-", "d4\u{ad}e5"]
        );
        // No dash fits after "bb": the word starts the next line whole and
        // pushes "dd" down.
        assert_eq!(
            windows("aaaa bb\u{ad}cccc dd", 70.0),
            ["aaaa ", "bb\u{ad}cccc ", "dd"]
        );
    }

    #[test]
    fn discretionary_hyphen_must_fit_and_reflows_the_following_lines() {
        assert_eq!(lines("ab\u{ad}cdef", 25.0, None), ["ab\u{ad}", "cd", "ef"]);
        assert_eq!(lines("ab\u{ad}cdef", 40.0, None), ["ab\u{ad}-", "cdef"]);
        assert_eq!(
            lines("abcde\u{ad}fghi", 30.0, None),
            ["abc", "de\u{ad}-", "fgh", "i"],
        );
    }

    /// Word for Mac 16.118 sets `tem-` 5.2pt past the edge of a justified
    /// 10.5pt line, which its thirteen spaces give up by a sixth of theirs.
    #[test]
    fn justified_line_can_narrow_the_spaces_before_a_hyphen() {
        use crate::line_metrics::WordLayoutPlatform::{Mac, Windows};
        let first = |word_platform, alignment: &str| {
            let text = "a b c d e tempor a";
            let style = ParagraphStyle {
                hyphenation: on(10.0),
                word_platform,
                alignment: alignment.into(),
                ..ParagraphStyle::default()
            };
            let run = RunStyle {
                start: 0,
                end: text.len(),
                properties: None,
                revision: None,
                hyperlink: None,
                inline_object: None,
            };
            let lines =
                wrap_text_into_lines(&Fixed::new(), text, &[run], 0.0, &style, 0, 133.0).unwrap();
            let width: f64 = lines[0].clusters.iter().map(|cluster| cluster.width).sum();
            (lines[0].hyphen.is_some(), width)
        };
        let (hyphen, width) = first(Mac, "both");
        assert!(hyphen && (width - 133.0).abs() < 1e-6, "{width}");
        assert!(!first(Mac, "left").0);
        assert!(first(Windows, "both").0);
        assert!(!first(Windows, "left").0);
    }

    #[test]
    fn a_line_within_the_zone_is_left_alone() {
        let text = "The quick hyphenation test text goes here";
        // 60px are left at the end of the first line: a wider zone keeps it.
        assert_eq!(lines(text, 150.0, on(70.0))[0], "The quick ");
    }

    #[test]
    fn the_hyphen_counts_toward_the_line_width() {
        let text = "The quick hyphenation test text goes here";
        let style = ParagraphStyle {
            hyphenation: on(20.0),
            ..ParagraphStyle::default()
        };
        let run = RunStyle {
            start: 0,
            end: text.len(),
            properties: None,
            revision: None,
            hyperlink: None,
            inline_object: None,
        };
        let wrapped =
            wrap_text_into_lines(&Fixed::new(), text, &[run], 0.0, &style, 0, 150.0).unwrap();
        let first: f64 = wrapped[0]
            .clusters
            .iter()
            .map(|cluster| cluster.width)
            .sum();
        assert_eq!(wrapped[0].hyphen, Some(LineHyphen { width: 10.0 }));
        assert_eq!(first, 130.0);
    }

    #[test]
    fn consecutive_hyphens_are_limited() {
        let text = "ab hyphenation hyphenation hyphenation hyphenation";
        let unlimited = lines(text, 130.0, on(10.0));
        let hyphens = |lines: &[String]| {
            lines
                .windows(2)
                .take_while(|pair| pair[0].ends_with('-'))
                .count()
        };
        let limited = lines(
            text,
            130.0,
            Some(ParagraphHyphenation {
                zone_px: 10.0,
                consecutive_limit: Some(1),
                hyphenate_caps: true,
            }),
        );
        assert_eq!(
            unlimited,
            [
                "ab hyphen-",
                "ation hyphen-",
                "ation hyphen-",
                "ation hyphen-",
                "ation"
            ]
        );
        assert!(hyphens(&unlimited) >= 2, "{unlimited:?}");
        assert_eq!(hyphens(&limited), 1, "{limited:?}");
        assert_eq!(limited[1], "ation ");
    }

    #[test]
    fn capitals_can_be_left_whole() {
        let text = "The quick HYPHENATION test";
        assert_eq!(lines(text, 150.0, on(20.0))[0], "The quick HY-");
        let caps_off = Some(ParagraphHyphenation {
            zone_px: 20.0,
            consecutive_limit: None,
            hyphenate_caps: false,
        });
        assert_eq!(lines(text, 150.0, caps_off)[0], "The quick ");
    }
}
