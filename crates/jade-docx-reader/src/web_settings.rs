//! The web settings part (`word/webSettings.xml`, ECMA-376 Part 1 §17.15.2):
//! the margins of the HTML `div`s a document opened from a web page had.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::HashMap;

/// Cumulative left and right margins of a web division, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DivMargins {
    pub left: f32,
    pub right: f32,
}

/// Left margin in points of each `w:div`, by id.
pub fn div_left_margins(xml: &str) -> HashMap<String, f32> {
    div_margins(xml)
        .into_iter()
        .map(|(id, div)| (id, div.left))
        .collect()
}

/// A nested division adds its margins to those of its parents. Siblings
/// share the parent margins but do not affect one another.
pub fn div_margins(xml: &str) -> HashMap<String, DivMargins> {
    let mut margins = HashMap::new();
    if !xml.contains("<w:div") {
        return margins;
    }
    let mut open: Vec<(Option<String>, DivMargins)> = Vec::new();
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) if element.name().as_ref() == b"w:div" => {
                let parent = open.last().map(|(_, div)| *div).unwrap_or_default();
                open.push((attribute(&element, b"w:id"), parent));
            }
            Ok(Event::Start(element) | Event::Empty(element))
                if matches!(element.name().as_ref(), b"w:marLeft" | b"w:marRight") =>
            {
                let twips = attribute(&element, b"w:val").and_then(|value| value.parse().ok());
                if let (Some((_, div)), Some(twips)) = (open.last_mut(), twips) {
                    if element.name().as_ref() == b"w:marLeft" {
                        div.left += twips_to_points(twips);
                    } else {
                        div.right += twips_to_points(twips);
                    }
                }
            }
            Ok(Event::End(element)) if element.name().as_ref() == b"w:div" => {
                if let Some((Some(id), div)) = open.pop() {
                    margins.insert(id, div);
                }
            }
            Ok(Event::Eof) | Err(_) => return margins,
            _ => {}
        }
    }
}

fn twips_to_points(twips: f32) -> f32 {
    if twips.is_finite() {
        twips / 20.0
    } else {
        0.0
    }
}

fn attribute(element: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    let attribute = element.try_get_attribute(name).ok()??;
    Some(String::from_utf8_lossy(&attribute.value).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_div_margins_follow_the_parent_chain() {
        let margins = div_margins(
            r#"<w:divs xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:div w:id="1"><w:marLeft w:val="240"/><w:marRight w:val="480"/><w:divsChild>
            <w:div w:id="2"><w:marLeft w:val="480"/><w:marRight w:val="240"/></w:div>
            <w:div w:id="3"><w:marRight w:val="NaN"/></w:div></w:divsChild></w:div>
            <w:div w:id="4"><w:marRight w:val="120"/></w:div></w:divs>"#,
        );
        assert_eq!(
            margins["1"],
            DivMargins {
                left: 12.0,
                right: 24.0
            }
        );
        assert_eq!(
            margins["2"],
            DivMargins {
                left: 36.0,
                right: 36.0
            }
        );
        assert_eq!(margins["3"], margins["1"]);
        assert_eq!(
            margins["4"],
            DivMargins {
                left: 0.0,
                right: 6.0
            }
        );
    }

    #[test]
    fn reads_the_left_margins_of_nested_divs() {
        let margins = div_left_margins(
            r#"<w:webSettings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:divs>
            <w:div w:id="1"><w:marLeft w:val="240"/><w:divsChild>
            <w:div w:id="2"><w:marLeft w:val="480"/></w:div></w:divsChild></w:div>
            <w:div w:id="3"><w:marLeft w:val="0"/></w:div></w:divs></w:webSettings>"#,
        );
        assert_eq!(margins["1"], 12.0);
        assert_eq!(margins["2"], 36.0);
        assert_eq!(margins["3"], 0.0);
    }
}
