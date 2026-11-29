//! Recover vertical Japanese prose from successive independently placed glyphs.
use super::{is_cjk, lines_of, piece_format, PageContent, TextPiece};
use crate::flow::{Block, FlowSection, LineSpacing, PageSetup, Paragraph, TextDirection};

pub(super) fn section(page: &PageContent, body_size: f64) -> Option<FlowSection> {
    if !page.pictures.is_empty()
        || !page.rules.is_empty()
        || page.rotation != 0
        || !page.width.is_finite()
        || !page.height.is_finite()
        || page
            .text
            .iter()
            .filter(|piece| glyph(piece))
            .take(3)
            .count()
            < 3
    {
        return None;
    }
    let (mut glyphs, margin): (Vec<_>, Vec<_>) = page
        .text
        .iter()
        .filter(|piece| !piece.text.trim().is_empty())
        .partition(|piece| glyph(piece));
    if glyphs.iter().chain(&margin).any(|piece| {
        !(piece.x >= 0.
            && piece.y >= 0.
            && piece.x + piece.width <= page.width
            && piece.y <= page.height)
    }) || tightly_spaced_horizontal_rows(&mut glyphs)
    {
        return None;
    }
    glyphs.sort_by(|a, b| center(b).total_cmp(&center(a)));
    let mut columns: Vec<Vec<&TextPiece>> = Vec::new();
    for piece in glyphs {
        match columns.last_mut() {
            Some(column) if center(column[0]) - center(piece) <= piece.size * 0.3 => {
                column.push(piece);
            }
            _ => columns.push(vec![piece]),
        }
    }
    for column in &mut columns {
        column.sort_by(|a, b| a.y.total_cmp(&b.y));
        if column.len() < 3 || !column.windows(2).all(|pair| successive(pair[0], pair[1])) {
            return None;
        }
    }
    let top = columns
        .iter()
        .map(|column| column[0].y - column[0].size)
        .fold(page.height, f64::min)
        .max(0.);
    let bottom = columns
        .iter()
        .map(|column| column.last().unwrap().y)
        .fold(top, f64::max);
    let (mut header, mut footer) = (Vec::new(), Vec::new());
    for piece in margin {
        if piece.upright && piece.y <= top && piece.y < page.height * 0.15 {
            header.push(piece.clone());
        } else if piece.upright
            && piece.y - piece.size >= bottom
            && piece.y - piece.size > page.height * 0.85
        {
            footer.push(piece.clone());
        } else {
            return None;
        }
    }
    let (header, header_distance) = margin_line(header, body_size, page.height, true)?;
    let (footer, footer_distance) = margin_line(footer, body_size, page.height, false)?;
    let rightmost = columns[0][0];
    let page_setup = PageSetup {
        width: twips(page.width),
        height: twips(page.height),
        top: twips(top),
        right: twips(page.width - center(rightmost) - rightmost.size / 2.),
        bottom: 0,
        left: 0,
        header: header_distance,
        footer: footer_distance,
    };
    let blocks = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let first = column[0];
            let after = columns
                .get(index + 1)
                .map(|next| center(first) - center(next[0]) - (first.size + next[0].size) / 2.);
            let mut paragraph = Paragraph {
                indent_left: twips(first.y - first.size - top) as i32,
                space_before: Some(0),
                space_after: Some(after.map_or(0, twips)),
                line_spacing: Some(LineSpacing::Exact(twips(first.size))),
                ..Paragraph::default()
            };
            for piece in column {
                paragraph.push_text(&piece.text, &piece_format(piece, body_size));
            }
            Block::Paragraph(paragraph)
        })
        .collect();
    Some(FlowSection {
        page: page_setup,
        text_direction: Some(TextDirection::TbRl),
        header,
        footer,
        blocks,
    })
}

fn glyph(piece: &TextPiece) -> bool {
    let mut chars = piece.text.chars();
    piece.upright
        && chars.next().is_some_and(is_cjk)
        && chars.next().is_none()
        && (0.15..=1.35).contains(&(piece.width / piece.size))
}

/// Horizontal text drawn a glyph at a time can also form an aligned grid.
fn tightly_spaced_horizontal_rows(glyphs: &mut [&TextPiece]) -> bool {
    glyphs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut remaining = glyphs;
    while let Some(first) = remaining.first() {
        let (y, tolerance) = (first.y, first.size * 0.18);
        let end = remaining.partition_point(|piece| piece.y - y <= tolerance);
        let (row, rest) = remaining.split_at_mut(end);
        row.sort_by(|a, b| center(a).total_cmp(&center(b)));
        if row.windows(2).any(|pair| {
            let pitch = center(pair[1]) - center(pair[0]);
            (0.45..=1.16).contains(&(pitch / pair[0].size.max(pair[1].size)))
        }) {
            return true;
        }
        remaining = rest;
    }
    false
}

fn successive(first: &TextPiece, second: &TextPiece) -> bool {
    let em = first.size.max(second.size);
    first.size.min(second.size) >= em * 0.8 && (0.65..=1.45).contains(&((second.y - first.y) / em))
}

fn margin_line(
    pieces: Vec<TextPiece>,
    body_size: f64,
    height: f64,
    header: bool,
) -> Option<(Vec<Block>, u32)> {
    if pieces.is_empty() {
        return Some((Vec::new(), 0));
    }
    if !pieces
        .iter()
        .any(|piece| piece.text.chars().count() > 1 && piece.width >= piece.size)
    {
        return None;
    }
    let lines = lines_of(pieces);
    let [line] = lines.as_slice() else {
        return None;
    };
    let mut paragraph = Paragraph {
        indent_left: twips(line.x0) as i32,
        space_before: Some(0),
        space_after: Some(0),
        ..Paragraph::default()
    };
    for piece in &line.pieces {
        paragraph.push_text(&piece.text, &piece_format(piece, body_size));
    }
    let distance = if header {
        line.y - line.size
    } else {
        height - line.y
    };
    Some((vec![Block::Paragraph(paragraph)], twips(distance)))
}

fn center(piece: &TextPiece) -> f64 {
    piece.x + piece.width / 2.
}

fn twips(points: f64) -> u32 {
    (points.max(0.) * 20.).round() as u32
}
