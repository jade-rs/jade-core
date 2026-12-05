//! Give run-level text alternatives the same editable shape as a paragraph
//! alternative. Each branch keeps its own content. Drawing branches retain
//! their original layout, including picture previews used by the reader.

use super::ChildKind;
use memchr::memmem;
use quick_xml::{
    events::{attributes::Attribute, BytesStart, Event},
    Reader, Writer,
};
use std::{borrow::Cow, ops::Range};

const ALTERNATE: &[u8] = b"mc:AlternateContent";

struct TextAlternate {
    opening_end: usize,
    end: usize,
    text_groups: Vec<Range<usize>>,
}

enum Container {
    Alternate,
    Branch(Option<Range<usize>>),
}

fn is_branch(name: &[u8]) -> bool {
    matches!(name, b"mc:Choice" | b"mc:Fallback")
}

/// Find uninterrupted groups of run children in each branch, including in
/// nested alternatives. Stop at the first child the run normalizer does not
/// recognize as text so drawing branches need no subtree walk here.
fn inspect(xml: &str, stack: &mut Vec<Container>) -> Option<TextAlternate> {
    stack.clear();
    let mut reader = Reader::from_str(xml);
    let Event::Start(start) = reader.read_event().ok()? else {
        return None;
    };
    if start.name().as_ref() != ALTERNATE {
        return None;
    }
    let opening_end = reader.buffer_position() as usize;
    stack.push(Container::Alternate);
    let mut text_groups = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().ok()?;
        match event {
            Event::Text(text) if text.trim_ascii().is_empty() => {}
            Event::Comment(_) | Event::PI(_) => {}
            Event::Start(element)
                if is_branch(element.name().as_ref())
                    && matches!(stack.last(), Some(Container::Alternate)) =>
            {
                stack.push(Container::Branch(None));
            }
            Event::Empty(element)
                if is_branch(element.name().as_ref())
                    && matches!(stack.last(), Some(Container::Alternate)) => {}
            Event::End(element)
                if is_branch(element.name().as_ref())
                    && matches!(stack.last(), Some(Container::Branch(_))) =>
            {
                if let Some(Container::Branch(Some(group))) = stack.pop() {
                    text_groups.push(group);
                }
            }
            Event::Start(element) if element.name().as_ref() == ALTERNATE => {
                let Some(Container::Branch(group)) = stack.last_mut() else {
                    return None;
                };
                if let Some(group) = group.take() {
                    text_groups.push(group);
                }
                stack.push(Container::Alternate);
            }
            Event::End(element)
                if element.name().as_ref() == ALTERNATE
                    && matches!(stack.last(), Some(Container::Alternate)) =>
            {
                stack.pop();
                if stack.is_empty() {
                    return (!text_groups.is_empty()).then_some(TextAlternate {
                        opening_end,
                        end: reader.buffer_position() as usize,
                        text_groups,
                    });
                }
            }
            Event::Start(ref element) | Event::Empty(ref element)
                if ChildKind::from_name(element.name().as_ref()) == ChildKind::Text =>
            {
                let Some(Container::Branch(group)) = stack.last_mut() else {
                    return None;
                };
                if matches!(event, Event::Start(_)) {
                    reader.read_to_end(element.name()).ok()?;
                }
                let end = reader.buffer_position() as usize;
                if let Some(group) = group {
                    group.end = end;
                } else {
                    *group = Some(start..end);
                }
            }
            _ => return None,
        }
    }
}

struct PendingAlternate {
    start: usize,
    alternate: TextAlternate,
    preceding_run: bool,
    following_run: bool,
}

#[derive(Default)]
struct Run {
    opening: Range<usize>,
    depth: usize,
    properties: Option<Range<usize>>,
    alternates: Vec<PendingAlternate>,
    has_first_child: bool,
    begins_with_alternate: bool,
    ends_with_alternate: bool,
}

impl Run {
    fn regular_child(&mut self) {
        if self.ends_with_alternate {
            if let Some(last) = self.alternates.last_mut() {
                last.following_run = true;
            }
        }
        self.has_first_child = true;
        self.ends_with_alternate = false;
    }

    fn alternate_child(&mut self, start: usize, alternate: TextAlternate) {
        self.alternates.push(PendingAlternate {
            start,
            alternate,
            preceding_run: self.has_first_child && !self.ends_with_alternate,
            following_run: false,
        });
        self.begins_with_alternate |= !self.has_first_child;
        self.has_first_child = true;
        self.ends_with_alternate = true;
    }

    fn finish(
        self,
        xml: &str,
        closing: Range<usize>,
        changes: &mut Vec<Change>,
    ) -> quick_xml::Result<()> {
        if self.alternates.is_empty() {
            return Ok(());
        }
        let source = &xml[self.opening.clone()];
        let properties = self
            .properties
            .as_ref()
            .map(|range| &xml[range.clone()])
            .unwrap_or("");
        let Event::Start(original) = Reader::from_str(source).read_event()? else {
            unreachable!("the run opener is a start event");
        };
        let mut branch_run = BytesStart::new("w:r");
        let mut declarations = Vec::new();
        for attribute in original.attributes() {
            let attribute = attribute?;
            if attribute.key.as_ref() == b"xmlns" || attribute.key.as_ref().starts_with(b"xmlns:") {
                declarations.push(attribute);
            } else {
                branch_run.push_attribute(attribute);
            }
        }
        let branch_opening = write_opening(branch_run)? + properties;
        let run_opening = source.to_owned() + properties;

        if self.begins_with_alternate {
            changes.push((self.opening, String::new()));
            if let Some(properties) = self.properties {
                changes.push((properties, String::new()));
            }
        }
        if self.ends_with_alternate {
            changes.push((closing, String::new()));
        }

        for pending in self.alternates {
            let PendingAlternate {
                start,
                alternate,
                preceding_run,
                following_run,
            } = pending;
            if preceding_run {
                changes.push((start..start, "</w:r>".into()));
            }
            // Choice/@Requires may name a prefix declared on the original
            // run. Move those bindings to the alternate, preserving any
            // declarations already local to that alternate.
            if !declarations.is_empty() {
                let end = start + alternate.opening_end;
                if let Some(opening) = with_inherited_declarations(&xml[start..end], &declarations)?
                {
                    changes.push((start..end, opening));
                }
            }
            for group in alternate.text_groups {
                let from = start + group.start;
                let to = start + group.end;
                changes.push((from..from, branch_opening.clone()));
                changes.push((to..to, "</w:r>".into()));
            }
            if following_run {
                let end = start + alternate.end;
                changes.push((end..end, run_opening.clone()));
            }
        }
        Ok(())
    }
}

type Change = (Range<usize>, String);

fn write_opening(element: BytesStart<'_>) -> quick_xml::Result<String> {
    let mut writer = Writer::new(Vec::new());
    writer.write_event(Event::Start(element))?;
    Ok(String::from_utf8(writer.into_inner()).expect("the XML source was UTF-8"))
}

fn with_inherited_declarations(
    xml: &str,
    declarations: &[Attribute<'_>],
) -> quick_xml::Result<Option<String>> {
    let Event::Start(mut opening) = Reader::from_str(xml).read_event()? else {
        unreachable!("the alternate opener is a start event");
    };
    let mut changed = false;
    for declaration in declarations {
        if opening
            .try_get_attribute(declaration.key.as_ref())?
            .is_none()
        {
            opening.push_attribute(declaration.clone());
            changed = true;
        }
    }
    changed.then(|| write_opening(opening)).transpose()
}

pub(super) fn lift(xml: &str) -> quick_xml::Result<Cow<'_, str>> {
    let mut stack = Vec::new();
    // Most alternates are drawings or already wrap whole runs. An inline
    // probe stops on the first nontext branch child, before scanning the
    // whole part or allocating a rewritten document.
    if !memmem::Finder::new(b"<mc:AlternateContent")
        .find_iter(xml.as_bytes())
        .any(|offset| inspect(&xml[offset..], &mut stack).is_some())
    {
        return Ok(Cow::Borrowed(xml));
    }
    let mut reader = Reader::from_str(xml);
    let mut runs: Vec<Run> = Vec::new();
    let mut depth = 0;
    let mut changes = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let end = reader.buffer_position() as usize;
        match event {
            Event::Start(element) if element.name().as_ref() == b"w:r" => {
                depth += 1;
                runs.push(Run {
                    opening: start..end,
                    depth,
                    ..Run::default()
                });
            }
            Event::Start(ref element) | Event::Empty(ref element) => {
                if let Some(run) = runs.last_mut().filter(|run| run.depth == depth) {
                    match element.name().as_ref() {
                        b"w:rPr" => {
                            if matches!(event, Event::Start(_)) {
                                reader.read_to_end(element.name())?;
                            }
                            run.properties = Some(start..reader.buffer_position() as usize);
                            continue;
                        }
                        ALTERNATE => {
                            if let Some(alternate) = inspect(&xml[start..], &mut stack) {
                                reader.read_to_end(element.name())?;
                                run.alternate_child(start, alternate);
                                continue;
                            }
                            run.regular_child();
                        }
                        _ => run.regular_child(),
                    }
                }
                depth += usize::from(matches!(event, Event::Start(_)));
            }
            Event::End(element) => {
                if element.name().as_ref() == b"w:r" {
                    if let Some(run) = runs.pop() {
                        run.finish(xml, start..end, &mut changes)?;
                    }
                }
                depth -= 1;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if changes.is_empty() {
        return Ok(Cow::Borrowed(xml));
    }
    changes.sort_by_key(|(range, _)| (range.start, range.end));
    let mut result = String::with_capacity(xml.len());
    let mut offset = 0;
    for (range, replacement) in changes {
        result.push_str(&xml[offset..range.start]);
        result.push_str(&replacement);
        offset = range.end;
    }
    result.push_str(&xml[offset..]);
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_text_alternatives_need_no_empty_runs() {
        let block = r#"<mc:AlternateContent><mc:Choice Requires="local"><w:t>Main</w:t></mc:Choice><mc:Fallback><w:t>Legacy</w:t></mc:Fallback></mc:AlternateContent>"#;
        let xml = format!(
            r#"<w:p><w:r xmlns:local="urn:feature"><w:rPr><w:b/></w:rPr>{block}{block}</w:r></w:p>"#
        );
        let expected_block = r#"<mc:AlternateContent xmlns:local="urn:feature"><mc:Choice Requires="local"><w:r><w:rPr><w:b/></w:rPr><w:t>Main</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:rPr><w:b/></w:rPr><w:t>Legacy</w:t></w:r></mc:Fallback></mc:AlternateContent>"#;
        let normalized = lift(&xml).unwrap();
        assert_eq!(
            normalized,
            format!("<w:p>{expected_block}{expected_block}</w:p>")
        );
        assert!(matches!(lift(&normalized).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn drawing_alternatives_keep_their_fallback() {
        let xml = r#"<w:p><w:r><w:t>Before</w:t><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline/></w:drawing></mc:Choice><mc:Fallback><w:pict/></mc:Fallback></mc:AlternateContent><w:t>After</w:t></w:r></w:p>"#;
        assert!(matches!(lift(xml).unwrap(), Cow::Borrowed(_)));
    }

    #[test]
    fn nested_text_alternatives_split_the_host_runs_and_keep_opening_scope() {
        let xml = r#"<w:p><w:r xmlns:local="urn:outer"><mc:AlternateContent xmlns:local="urn:inner"><mc:Choice Requires="local"><w:t>first</w:t><!--keep--><mc:AlternateContent><mc:Choice Requires="local"><w:tab/></mc:Choice><mc:Fallback><w:t>alternate</w:t></mc:Fallback></mc:AlternateContent><w:t>last</w:t></mc:Choice><mc:Fallback/></mc:AlternateContent></w:r></w:p>"#;
        let expected = r#"<w:p><mc:AlternateContent xmlns:local="urn:inner"><mc:Choice Requires="local"><w:r><w:t>first</w:t></w:r><!--keep--><mc:AlternateContent><mc:Choice Requires="local"><w:r><w:tab/></w:r></mc:Choice><mc:Fallback><w:r><w:t>alternate</w:t></w:r></mc:Fallback></mc:AlternateContent><w:r><w:t>last</w:t></w:r></mc:Choice><mc:Fallback/></mc:AlternateContent></w:p>"#;
        assert_eq!(lift(xml).unwrap(), expected);
    }
}
