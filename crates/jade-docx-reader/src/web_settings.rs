//! The web settings part (`word/webSettings.xml`, ECMA-376 Part 1 §17.15.2):
//! the margins of the HTML `div`s a document opened from a web page had.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::HashMap;

/// Left margin in points of each `w:div`, by id. A nested `div` starts where
/// the one around it does.
pub fn div_left_margins(xml: &str) -> HashMap<String, f32> {
    let mut margins = HashMap::new();
    let mut open: Vec<(String, f32)> = Vec::new();
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) if element.name().as_ref() == b"w:div" => {
                let left = open.last().map_or(0.0, |(_, left)| *left);
                open.push((attribute(&element, b"w:id").unwrap_or_default(), left));
            }
            Ok(Event::Start(element) | Event::Empty(element))
                if element.name().as_ref() == b"w:marLeft" =>
            {
                let twips = attribute(&element, b"w:val").and_then(|value| value.parse().ok());
                if let (Some((_, left)), Some(twips)) = (open.last_mut(), twips) {
                    *left += twips_to_points(twips);
                }
            }
            Ok(Event::End(element)) if element.name().as_ref() == b"w:div" => {
                if let Some((id, left)) = open.pop() {
                    margins.insert(id, left);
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
