//! Tracked changes inside the text boxes the editor gives no surface of
//! their own (#1144): a box in a `wpg:wgp` group, and a box inside another
//! box. The editor holds no paragraphs for them, so a review decision takes
//! their changes from the XML, alike in every copy of the box (the DrawingML
//! one and its VML fallback), and joins their paragraphs there as Word does.

use super::*;

/// The changes a mark or a run can carry.
const CHANGES: [&str; 4] = ["ins", "del", "moveFrom", "moveTo"];

pub(super) fn local(element: &XmlElement) -> &str {
    element.name.rsplit(':').next().unwrap_or_default()
}

pub(super) fn child_elements(element: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    element.children.iter().filter_map(|node| match node {
        XmlNode::Element(child) => Some(child),
        _ => None,
    })
}

pub(super) fn kind(change: &str) -> Option<RevisionKind> {
    match change {
        "ins" => Some(RevisionKind::Inserted),
        "del" => Some(RevisionKind::Deleted),
        "moveFrom" => Some(RevisionKind::MovedFrom),
        "moveTo" => Some(RevisionKind::MovedTo),
        _ => None,
    }
}

pub(super) fn revision_id(element: &XmlElement) -> Option<String> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name.rsplit(':').next() == Some("id"))
        .map(|attribute| attribute.value.clone())
}

/// Where a copy of a box sits, the same for every copy: the `w:r` holding
/// the outermost box, then for each box on the way in its place among the
/// boxes of its run (the DrawingML ones and the VML ones counted apart) and,
/// for a box inside it, the path of its paragraph and the place of the run
/// holding that box.
type BoxKey = (XmlNodeId, Vec<usize>);

/// Parts [`BoxKey`]'s steps, which have no fixed length.
const STEP: usize = usize::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Branch {
    Only,
    Choice,
    Fallback,
}

/// Every `w:txbxContent` under `element` with its [`BoxKey`].
fn collect_boxes(element: &XmlElement, boxes: &mut Vec<(BoxKey, XmlNodeId)>) {
    match local(element) {
        "r" => collect_run_boxes(element, (element.id, Vec::new()), boxes),
        "txbxContent" => {}
        _ => {
            for child in child_elements(element) {
                collect_boxes(child, boxes);
            }
        }
    }
}

fn collect_run_boxes(run: &XmlElement, key: BoxKey, boxes: &mut Vec<(BoxKey, XmlNodeId)>) {
    let mut found = Vec::new();
    run_box_contents(run, Branch::Only, &mut found);
    let mut places: HashMap<Branch, usize> = HashMap::new();
    for (branch, content) in found {
        let place = places.entry(branch).or_default();
        let mut key = key.clone();
        key.1.push(*place);
        *place += 1;
        boxes.push((key.clone(), content.id));
        for (path, paragraph) in box_paragraphs(content) {
            for (place, run) in host_runs(paragraph).into_iter().enumerate() {
                let mut key = key.clone();
                key.1.push(STEP);
                key.1.extend(&path);
                key.1.extend([STEP, place]);
                collect_run_boxes(run, key, boxes);
            }
        }
    }
}

/// The `w:txbxContent`s of the boxes in `element` (a `w:r`), DrawingML
/// first, but not those of boxes inside them.
fn run_box_contents<'a>(
    element: &'a XmlElement,
    branch: Branch,
    out: &mut Vec<(Branch, &'a XmlElement)>,
) {
    for child in child_elements(element) {
        match local(child) {
            "txbxContent" => out.push((branch, child)),
            "Choice" => run_box_contents(child, Branch::Choice, out),
            "Fallback" => run_box_contents(child, Branch::Fallback, out),
            _ => run_box_contents(child, branch, out),
        }
    }
}

/// The first element named `name` under `element`, outside the boxes in it.
fn find_descendant<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    child_elements(element).find_map(|child| {
        if local(child) == name {
            Some(child)
        } else if local(child) == "txbxContent" {
            None
        } else {
            find_descendant(child, name)
        }
    })
}

/// The run bound to the `w:r` `id` among the paragraphs of `elements` and
/// their tables.
fn find_run(elements: &[BodyElement], id: XmlNodeId) -> Option<&Run> {
    elements.iter().find_map(|element| match element {
        BodyElement::Paragraph(paragraph) => {
            paragraph.runs.iter().find(|run| run.node_id == Some(id))
        }
        BodyElement::Table(table) => table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .find_map(|cell| find_run(&cell.blocks, id)),
        BodyElement::Math(_) => None,
    })
}

fn find_run_mut(elements: &mut [BodyElement], id: XmlNodeId) -> Option<&mut Run> {
    elements.iter_mut().find_map(|element| match element {
        BodyElement::Paragraph(paragraph) => paragraph
            .runs
            .iter_mut()
            .find(|run| run.node_id == Some(id)),
        BodyElement::Table(table) => table
            .rows
            .iter_mut()
            .flat_map(|row| &mut row.cells)
            .find_map(|cell| find_run_mut(&mut cell.blocks, id)),
        BodyElement::Math(_) => None,
    })
}

/// The paragraphs of `blocks`, in their tables too, in order.
fn collect_paragraphs_mut<'a>(blocks: &'a mut [BodyElement], out: &mut Vec<&'a mut Paragraph>) {
    for block in blocks {
        match block {
            BodyElement::Paragraph(paragraph) => out.push(paragraph),
            BodyElement::Table(table) => {
                for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    collect_paragraphs_mut(&mut cell.blocks, out);
                }
            }
            BodyElement::Math(_) => {}
        }
    }
}

/// The paragraphs of a box's `content`, with their paths (element child
/// indices) in it: in its tables and content controls too, but not in a box
/// inside it.
fn box_paragraphs(content: &XmlElement) -> Vec<(Vec<usize>, &XmlElement)> {
    fn walk<'a>(
        element: &'a XmlElement,
        path: &mut Vec<usize>,
        out: &mut Vec<(Vec<usize>, &'a XmlElement)>,
    ) {
        for (index, child) in child_elements(element).enumerate() {
            path.push(index);
            match local(child) {
                "p" => out.push((path.clone(), child)),
                "txbxContent" | "r" => {}
                _ => walk(child, path, out),
            }
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(content, &mut Vec::new(), &mut out);
    out
}

/// Whether a walk for the runs of a paragraph goes into `element`.
fn holds_runs(element: &XmlElement) -> bool {
    !matches!(local(element), "pPr" | "r" | "txbxContent")
}

pub(super) fn is_change(element: &XmlElement) -> bool {
    CHANGES.contains(&local(element))
}

/// The `w:r`s of `paragraph`, in its tracked changes, hyperlinks and the
/// like too.
fn host_runs(paragraph: &XmlElement) -> Vec<&XmlElement> {
    fn walk<'a>(element: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
        for child in child_elements(element) {
            if local(child) == "r" {
                out.push(child);
            } else if holds_runs(child) {
                walk(child, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(paragraph, &mut out);
    out
}

/// The tracked changes wrapping runs of `paragraph`, outer first.
fn run_changes(paragraph: &XmlElement) -> Vec<&XmlElement> {
    fn walk<'a>(element: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
        for child in child_elements(element) {
            if is_change(child) {
                out.push(child);
            }
            if holds_runs(child) {
                walk(child, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(paragraph, &mut out);
    out
}

/// The paragraph mark's `w:rPr` of `paragraph`.
fn mark_properties(paragraph: &XmlElement) -> Option<&XmlElement> {
    child_elements(paragraph)
        .find(|child| local(child) == "pPr")
        .and_then(|p_pr| child_elements(p_pr).find(|child| local(child) == "rPr"))
}

/// The tracked changes on `paragraph`'s mark: an insertion, a deletion,
/// and the move Word records on the mark of a whole paragraph it moves.
fn mark_changes(paragraph: &XmlElement) -> Vec<&XmlElement> {
    mark_properties(paragraph)
        .map(|r_pr| {
            child_elements(r_pr)
                .filter(|mark| CHANGES.contains(&local(mark)))
                .collect()
        })
        .unwrap_or_default()
}

/// A tracked change in one copy of a box.
struct Change {
    name: String,
    id: Option<String>,
}

impl Change {
    fn of(element: &XmlElement) -> Self {
        Self {
            name: local(element).to_owned(),
            id: revision_id(element),
        }
    }
}

/// A paragraph of one copy of a box and its changes.
struct BoxParagraph {
    path: Vec<usize>,
    id: XmlNodeId,
    marks: Vec<Change>,
    runs: Vec<Change>,
}

/// One copy of a box: its paragraphs.
struct BoxCopy {
    paragraphs: Vec<BoxParagraph>,
}

impl BoxCopy {
    fn read(content: &XmlElement) -> Self {
        Self {
            paragraphs: box_paragraphs(content)
                .into_iter()
                .map(|(path, paragraph)| BoxParagraph {
                    path,
                    id: paragraph.id,
                    marks: mark_changes(paragraph)
                        .into_iter()
                        .map(Change::of)
                        .collect(),
                    runs: run_changes(paragraph).into_iter().map(Change::of).collect(),
                })
                .collect(),
        }
    }

    fn has_changes(&self) -> bool {
        self.paragraphs
            .iter()
            .any(|paragraph| !paragraph.marks.is_empty() || !paragraph.runs.is_empty())
    }

    /// Whether `other` is the same box: the same paragraphs with the same
    /// changes, whatever their ids.
    fn pairs_with(&self, other: &Self) -> bool {
        let names = |changes: &[Change]| {
            changes
                .iter()
                .map(|change| change.name.clone())
                .collect::<Vec<_>>()
        };
        self.paragraphs.len() == other.paragraphs.len()
            && self.paragraphs.iter().zip(&other.paragraphs).all(|(a, b)| {
                a.path == b.path
                    && names(&a.marks) == names(&b.marks)
                    && names(&a.runs) == names(&b.runs)
            })
    }
}

/// The changes a decision takes in one box, by their place in each copy.
struct BoxDecision {
    /// The `w:r` holding the outermost box around this one.
    host: XmlNodeId,
    copies: Vec<BoxCopy>,
    /// For each paragraph, the places among its mark's changes taken.
    marks: Vec<Vec<usize>>,
    /// For each paragraph, the places among its run changes taken.
    runs: Vec<Vec<usize>>,
}

impl BoxDecision {
    fn count(&self) -> usize {
        self.marks.iter().chain(&self.runs).map(Vec::len).sum()
    }
}

impl WordDocument {
    /// Takes the tracked changes `decision` decides out of every box with no
    /// surface of its own, in all of the box's copies: a change named by its
    /// id in one copy is taken from the others too. A change on a box
    /// paragraph's mark whose decision deletes the mark joins the paragraph
    /// with the next one, as Word does; the box's last paragraph has none,
    /// and its mark only loses the change. With a `range`, only the boxes in
    /// its paragraphs (or in the boxes of its text box paragraphs) are
    /// decided. Targets name changes in the editor's paragraphs, which these
    /// boxes have none of. Returns how many changes it took.
    pub(super) fn decide_unsurfaced_text_box_changes(
        &mut self,
        decision: RevisionDecision,
        kind_filter: Option<&RevisionKind>,
        id_filter: Option<RevisionIdFilter<'_>>,
        range: Option<(usize, usize)>,
        targets: Option<&RevisionTargets>,
    ) -> Result<usize, String> {
        if targets.is_some() {
            return Ok(0);
        }
        let decisions = self.unsurfaced_text_box_decisions(kind_filter, id_filter, range);
        let count = decisions.iter().map(BoxDecision::count).sum();
        let Some(raw) = self.raw_document.as_mut() else {
            return Ok(0);
        };
        let mut hosts = Vec::new();
        for decided in &decisions {
            for copy in &decided.copies {
                decide_box_copy(raw, decision, copy, decided)?;
            }
            if !hosts.contains(&decided.host) {
                hosts.push(decided.host);
            }
        }
        if count > 0 {
            self.refresh_unsurfaced_text_boxes(&hosts);
        }
        Ok(count)
    }

    /// Reads what the editor holds of the boxes with no surface in each
    /// host run of `hosts` again from the XML a decision changed: a box's
    /// blocks are drawn from it, and an editable box's paragraph holding
    /// one writes it back from them when edited (#1144 review: left as
    /// loaded, an Enter there wrote the decided changes back).
    fn refresh_unsurfaced_text_boxes(&mut self, hosts: &[XmlNodeId]) {
        let surfaced = self.text_box_surface_host_runs();
        let mut refreshed = Vec::new();
        for &host in hosts {
            let (Some(raw_run), Some(mut run)) = (
                self.raw_document.as_ref().and_then(|raw| raw.element(host)),
                self.document
                    .as_ref()
                    .and_then(|document| document.body.as_ref())
                    .and_then(|body| find_run(&body.elements, host))
                    .cloned(),
            ) else {
                continue;
            };
            // An editable box keeps its paragraphs (and their ties to the
            // XML): only the boxes inside them are read again.
            self.refresh_run_boxes(&mut run, raw_run, !surfaced.contains(&host));
            refreshed.push((host, run));
        }
        if refreshed.is_empty() {
            return;
        }
        if let Some(body) = self
            .document_mut()
            .and_then(|document| document.body.as_mut())
        {
            for (host, run) in refreshed {
                if let Some(target) = find_run_mut(&mut body.elements, host) {
                    *target = run;
                }
            }
        }
        self.rebuild_paragraph_surfaces();
    }

    /// Reads the boxes of `run` again from `raw_run`, its `w:r`: its own
    /// box too when `whole`, otherwise only those inside its box's
    /// paragraphs.
    fn refresh_run_boxes(&self, run: &mut Run, raw_run: &XmlElement, whole: bool) {
        let mut contents = Vec::new();
        run_box_contents(raw_run, Branch::Only, &mut contents);
        if let (Some(text_box), Some((_, content))) = (run.text_box.as_mut(), contents.first()) {
            if whole {
                if let Some((blocks, text)) = self.text_box_blocks(content) {
                    text_box.blocks = blocks;
                    text_box.text = text;
                }
            } else {
                self.refresh_nested_boxes(&mut text_box.blocks, content);
            }
        }
        if let (Some(group), Some(raw_group)) = (
            run.image
                .as_mut()
                .and_then(|image| image.shape_group.as_mut()),
            find_descendant(raw_run, "wgp"),
        ) {
            self.refresh_group_texts(group, raw_group);
        }
    }

    /// Reads the text of the shapes of `group` again from `raw_group`, its
    /// `wpg:wgp` or `wpg:grpSp`.
    fn refresh_group_texts(&self, group: &mut RunShapeGroup, raw_group: &XmlElement) {
        let shapes: Vec<&XmlElement> = child_elements(raw_group)
            .filter(|child| matches!(local(child), "wsp" | "pic"))
            .collect();
        let groups: Vec<&XmlElement> = child_elements(raw_group)
            .filter(|child| local(child) == "grpSp")
            .collect();
        if shapes.len() != group.children.len() || groups.len() != group.groups.len() {
            return;
        }
        for (shape, raw_shape) in group.children.iter_mut().zip(shapes) {
            if let Some((blocks, text)) = find_descendant(raw_shape, "txbxContent")
                .and_then(|content| self.text_box_blocks(content))
            {
                shape.blocks = jade_docx_reader::document::GroupedStory(blocks);
                shape.text = text;
            }
        }
        for (group, raw_group) in group.groups.iter_mut().zip(groups) {
            self.refresh_group_texts(group, raw_group);
        }
    }

    /// Reads the boxes in the paragraphs `blocks` hold again from those of
    /// `content`, the box's `w:txbxContent` they were read from.
    fn refresh_nested_boxes(&self, blocks: &mut [BodyElement], content: &XmlElement) {
        let mut paragraphs = Vec::new();
        collect_paragraphs_mut(blocks, &mut paragraphs);
        let raw_paragraphs = box_paragraphs(content);
        if paragraphs.len() != raw_paragraphs.len() {
            return;
        }
        for (paragraph, (_, raw_paragraph)) in paragraphs.into_iter().zip(raw_paragraphs) {
            let runs: Vec<&mut Run> = paragraph
                .runs
                .iter_mut()
                .filter(|run| {
                    run.text_box.is_some()
                        || run
                            .image
                            .as_ref()
                            .is_some_and(|image| image.shape_group.is_some())
                })
                .collect();
            let raw_runs: Vec<&XmlElement> = host_runs(raw_paragraph)
                .into_iter()
                .filter(|run| {
                    find_descendant(run, "txbxContent").is_some()
                        || find_descendant(run, "wgp").is_some()
                })
                .collect();
            if runs.len() != raw_runs.len() {
                continue;
            }
            for (run, raw_run) in runs.into_iter().zip(raw_runs) {
                self.refresh_run_boxes(run, raw_run, true);
            }
        }
    }

    /// The blocks and text of the box whose `w:txbxContent` is `content`,
    /// read as loading reads them, with the document's styles and theme.
    fn text_box_blocks(&self, content: &XmlElement) -> Option<(Vec<BodyElement>, String)> {
        let inner: String = child_elements(content)
            .map(super::rewrite::element_xml)
            .collect();
        let (elements, text) = DocumentParser::new().parse_text_box_xml(&inner).ok()?;
        let mut parsed = Document {
            body: Some(Body { elements }),
            ..Document::default()
        };
        if let (Some(package), Some(part)) = (self.package.as_ref(), self.document_part.as_ref()) {
            Self::resolve_images(&mut parsed, part, package);
        }
        if let Some(part) = self.document_part.as_ref() {
            Self::resolve_hyperlinks(&mut parsed, part);
        }
        if let Some(styles) = self.styles_part.as_ref() {
            Self::apply_style_paragraph_defaults_to_document(
                &mut parsed,
                styles,
                self.loaded_document_settings()
                    .compat
                    .setting_on("overrideTableStyleFontSizeAndJustification"),
            );
            Self::apply_table_style_cell_margins_to_document(&mut parsed, styles);
            Self::apply_table_styles_to_document(&mut parsed, styles);
            Self::apply_style_numbering_to_document(&mut parsed, styles);
            Self::apply_run_font_defaults_to_document(&mut parsed, styles);
        }
        if let Some(theme) = self.loaded_theme_part().as_ref() {
            Self::apply_theme_to_document(
                &mut parsed,
                theme,
                &self.loaded_document_settings().color_scheme_mapping,
            );
        }
        Some((parsed.body?.elements, text))
    }

    fn unsurfaced_text_box_decisions(
        &self,
        kind_filter: Option<&RevisionKind>,
        id_filter: Option<RevisionIdFilter<'_>>,
        range: Option<(usize, usize)>,
    ) -> Vec<BoxDecision> {
        let Some(raw) = self.raw_document.as_ref() else {
            return Vec::new();
        };
        // The boxes in the range's paragraphs, in every copy of a text box
        // paragraph.
        let in_range = range.map(|(start, end)| {
            let mut contents = HashSet::new();
            fn collect(element: &XmlElement, contents: &mut HashSet<XmlNodeId>) {
                if local(element) == "txbxContent" {
                    contents.insert(element.id);
                }
                for child in child_elements(element) {
                    collect(child, contents);
                }
            }
            for index in start..=end {
                let elements = if self.is_story_paragraph_surface(index) {
                    self.text_box_paragraph_element_ids(index)
                } else {
                    self.paragraph(index)
                        .and_then(|paragraph| paragraph.node_id)
                        .into_iter()
                        .collect()
                };
                for element in elements.into_iter().filter_map(|id| raw.element(id)) {
                    collect(element, &mut contents);
                }
            }
            contents
        });
        if in_range.as_ref().is_some_and(HashSet::is_empty) {
            return Vec::new();
        }

        let mut found = Vec::new();
        collect_boxes(raw.root(), &mut found);
        let mut keys: Vec<BoxKey> = Vec::new();
        let mut boxes: HashMap<BoxKey, Vec<XmlNodeId>> = HashMap::new();
        for (key, content) in found {
            let copies = boxes.entry(key.clone()).or_default();
            if copies.is_empty() {
                keys.push(key);
            }
            copies.push(content);
        }
        let mut candidates: Vec<(BoxKey, Vec<BoxCopy>)> = Vec::new();
        for key in keys {
            let contents = &boxes[&key];
            if in_range
                .as_ref()
                .is_some_and(|in_range| !contents.iter().any(|id| in_range.contains(id)))
            {
                continue;
            }
            let copies: Vec<BoxCopy> = contents
                .iter()
                .filter_map(|id| raw.element(*id))
                .map(BoxCopy::read)
                .collect();
            if copies.iter().any(BoxCopy::has_changes) {
                candidates.push((key, copies));
            }
        }
        if candidates.is_empty() {
            return Vec::new();
        }
        // A box straight in a run the editor gives a surface to is decided
        // with the editor's paragraphs.
        let surfaced = if candidates.iter().any(|(key, _)| key.1.len() == 1) {
            self.text_box_surface_host_runs()
        } else {
            HashSet::new()
        };

        let mut decisions = Vec::new();
        for (key, copies) in candidates {
            if key.1.len() == 1 && surfaced.contains(&key.0) {
                continue;
            }
            // Copies that differ (one saved by an older editor, say) are
            // each a box of their own.
            let mut groups: Vec<Vec<BoxCopy>> = Vec::new();
            for copy in copies {
                match groups.iter_mut().find(|group| group[0].pairs_with(&copy)) {
                    Some(group) => group.push(copy),
                    None => groups.push(vec![copy]),
                }
            }
            for copies in groups {
                let selected = |changes: &dyn Fn(&BoxCopy) -> &Change| {
                    let first = changes(&copies[0]);
                    kind(&first.name)
                        .is_some_and(|kind| kind_filter.is_none_or(|filter| filter == &kind))
                        && id_filter.is_none_or(|filter| {
                            copies
                                .iter()
                                .any(|copy| filter.matches(changes(copy).id.as_deref()))
                        })
                };
                let mut marks = Vec::new();
                let mut runs = Vec::new();
                for (index, paragraph) in copies[0].paragraphs.iter().enumerate() {
                    marks.push(
                        (0..paragraph.marks.len())
                            .filter(|&place| {
                                selected(&|copy: &BoxCopy| &copy.paragraphs[index].marks[place])
                            })
                            .collect::<Vec<_>>(),
                    );
                    runs.push(
                        (0..paragraph.runs.len())
                            .filter(|&place| {
                                selected(&|copy: &BoxCopy| &copy.paragraphs[index].runs[place])
                            })
                            .collect::<Vec<_>>(),
                    );
                }
                let decided = BoxDecision {
                    host: key.0,
                    copies,
                    marks,
                    runs,
                };
                if decided.count() > 0 {
                    decisions.push(decided);
                }
            }
        }
        decisions
    }

    /// The `w:r`s holding a text box the editor gives a surface.
    fn text_box_surface_host_runs(&self) -> HashSet<XmlNodeId> {
        let Some(body) = self
            .document
            .as_ref()
            .and_then(|document| document.body.as_ref())
        else {
            return HashSet::new();
        };
        let mut hosts = HashSet::new();
        let mut last: Option<(&[PathEntry], usize)> = None;
        for surface in &self.paragraph_surfaces {
            let ParagraphSurface::TextBox {
                host_path,
                run_index,
                ..
            } = surface
            else {
                continue;
            };
            // A box's paragraphs are next to each other.
            if last == Some((host_path.as_slice(), *run_index)) {
                continue;
            }
            last = Some((host_path.as_slice(), *run_index));
            hosts.extend(
                Self::locate_paragraph(&body.elements, host_path)
                    .and_then(|paragraph| paragraph.runs.get(*run_index))
                    .and_then(|run| run.node_id),
            );
        }
        hosts
    }
}

/// Takes `decided`'s changes out of `copy`, then joins the paragraphs whose
/// mark the decision deletes, last first.
fn decide_box_copy(
    raw: &mut DocxXmlDocument,
    decision: RevisionDecision,
    copy: &BoxCopy,
    decided: &BoxDecision,
) -> Result<(), String> {
    let mut joins = Vec::new();
    for (index, paragraph) in copy.paragraphs.iter().enumerate() {
        let marks = &decided.marks[index];
        let runs = &decided.runs[index];
        if marks.is_empty() && runs.is_empty() {
            continue;
        }
        // An earlier decision took the run holding this copy.
        let Some(element) = raw.element_mut(paragraph.id) else {
            continue;
        };
        if !runs.is_empty() {
            let children = std::mem::take(&mut element.children);
            element.children = decide_run_changes(children, &mut 0, runs, decision);
        }
        if !marks.is_empty() {
            if let Some(r_pr) = element
                .children
                .iter_mut()
                .find_map(|node| match node {
                    XmlNode::Element(p_pr) if local(p_pr) == "pPr" => Some(p_pr),
                    _ => None,
                })
                .and_then(|p_pr| {
                    p_pr.children.iter_mut().find_map(|node| match node {
                        XmlNode::Element(r_pr) if local(r_pr) == "rPr" => Some(r_pr),
                        _ => None,
                    })
                })
            {
                let mut place = 0;
                r_pr.children.retain(|node| {
                    let XmlNode::Element(mark) = node else {
                        return true;
                    };
                    if !CHANGES.contains(&local(mark)) {
                        return true;
                    }
                    place += 1;
                    !marks.contains(&(place - 1))
                });
            }
            if marks
                .iter()
                .any(|&place| deletes_mark(decision, &paragraph.marks[place].name))
            {
                joins.push(paragraph.id);
            }
        }
        raw.rebuild_index_for_subtree(paragraph.id);
    }
    for paragraph in joins.into_iter().rev() {
        join_with_next(raw, paragraph)?;
    }
    Ok(())
}

/// Whether deciding a change of a paragraph's mark named `change` deletes
/// the mark, joining the paragraph with the next one.
fn deletes_mark(decision: RevisionDecision, change: &str) -> bool {
    kind(change).is_some_and(|kind| decision.removes(&kind))
}

/// `nodes` with the run changes at `selected` places (counted from
/// `place`, outer first, as [`run_changes`] lists them) decided: the
/// content a decision keeps stays without its change, the rest goes.
fn decide_run_changes(
    nodes: Vec<XmlNode>,
    place: &mut usize,
    selected: &[usize],
    decision: RevisionDecision,
) -> Vec<XmlNode> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        let XmlNode::Element(mut element) = node else {
            out.push(node);
            continue;
        };
        if is_change(&element) {
            let this = *place;
            *place += 1;
            let children = std::mem::take(&mut element.children);
            element.children = decide_run_changes(children, place, selected, decision);
            if !selected.contains(&this) {
                out.push(XmlNode::Element(element));
                continue;
            }
            let removes = matches!(
                (decision, local(&element)),
                (RevisionDecision::Accept, "del" | "moveFrom")
                    | (RevisionDecision::Reject, "ins" | "moveTo")
            );
            if !removes {
                if matches!(local(&element), "del" | "moveFrom") {
                    restore_deleted_text(&mut element.children);
                }
                out.extend(element.children);
            }
        } else {
            if holds_runs(&element) {
                let children = std::mem::take(&mut element.children);
                let had_content = children
                    .iter()
                    .any(|node| matches!(node, XmlNode::Element(_)));
                element.children = decide_run_changes(children, place, selected, decision);
                // A hyperlink whose every run the decision took goes with
                // them, as in Word.
                if local(&element) == "hyperlink"
                    && had_content
                    && !element
                        .children
                        .iter()
                        .any(|node| matches!(node, XmlNode::Element(_)))
                {
                    continue;
                }
            }
            out.push(XmlNode::Element(element));
        }
    }
    out
}

/// Turns the deleted text of a rejected deletion back into text, but for
/// that of a deletion inside it, which is still tracked, and of a box
/// inside it, a story of its own.
pub(super) fn restore_deleted_text(nodes: &mut [XmlNode]) {
    for node in nodes {
        let XmlNode::Element(element) = node else {
            continue;
        };
        match local(element) {
            "del" | "moveFrom" | "txbxContent" => continue,
            "delText" | "delInstrText" => {
                let prefix = &element.name[..element.name.len() - local(element).len()];
                let name = if local(element) == "delText" {
                    "t"
                } else {
                    "instrText"
                };
                element.name = format!("{prefix}{name}");
            }
            _ => {}
        }
        restore_deleted_text(&mut element.children);
    }
}

/// Joins `paragraph` with the paragraph after it, as Word does when its
/// mark goes: the next paragraph's runs move to its end, and the next
/// paragraph's mark changes take the place of its own (the next mark is the
/// one the joined paragraph ends with). A paragraph without content leaves
/// the next one as it is. Nothing follows a box's last paragraph, or a cell's.
pub(super) fn join_with_next(
    raw: &mut DocxXmlDocument,
    paragraph: XmlNodeId,
) -> Result<(), String> {
    let parent = raw
        .parent_id(paragraph)
        .ok_or("text box paragraph XML was lost")?;
    let p_pr_id = raw.allocate_node_id();
    let r_pr_id = raw.allocate_node_id();
    let container = raw
        .element_mut(parent)
        .ok_or("text box paragraph XML was lost")?;
    let at = container
        .children
        .iter()
        .position(|node| matches!(node, XmlNode::Element(element) if element.id == paragraph))
        .ok_or("text box paragraph XML was lost")?;
    // Bookmarks and the ranges of comments and moves between the two stay
    // where they are.
    let Some(next_at) = container.children[at + 1..]
        .iter()
        .position(|node| match node {
            XmlNode::Element(element) => !matches!(
                local(element),
                "bookmarkStart"
                    | "bookmarkEnd"
                    | "commentRangeStart"
                    | "commentRangeEnd"
                    | "moveFromRangeStart"
                    | "moveFromRangeEnd"
                    | "moveToRangeStart"
                    | "moveToRangeEnd"
                    | "permStart"
                    | "permEnd"
                    | "proofErr"
            ),
            _ => false,
        })
        .map(|offset| at + 1 + offset)
    else {
        return Ok(());
    };
    if !matches!(&container.children[next_at], XmlNode::Element(next) if local(next) == "p") {
        return Ok(());
    }
    let XmlNode::Element(next) = container.children.remove(next_at) else {
        unreachable!("checked to be an element above");
    };
    if let XmlNode::Element(head) = &mut container.children[at] {
        if super::is_emptied_paragraph(head) {
            head.children = next.children;
            raw.rebuild_index_for_subtree(parent);
            return Ok(());
        }
    }
    let mut next_marks = Vec::new();
    let mut moved = Vec::new();
    for node in next.children {
        match node {
            XmlNode::Element(p_pr) if local(&p_pr) == "pPr" => {
                for node in p_pr.children {
                    if let XmlNode::Element(r_pr) = node {
                        if local(&r_pr) == "rPr" {
                            next_marks.extend(r_pr.children.into_iter().filter(
                                |node| matches!(node, XmlNode::Element(mark) if is_change(mark)),
                            ));
                        }
                    }
                }
            }
            node => moved.push(node),
        }
    }
    let XmlNode::Element(head) = &mut container.children[at] else {
        unreachable!("found as an element above");
    };
    let prefix = head.name[..head.name.len() - local(head).len()].to_owned();
    let has = |element: &XmlElement, name: &str| {
        child_elements(element).any(|child| local(child) == name)
    };
    if !has(head, "pPr") && !next_marks.is_empty() {
        head.children.insert(
            0,
            XmlNode::Element(XmlElement {
                id: p_pr_id,
                name: format!("{prefix}pPr"),
                attributes: Vec::new(),
                children: Vec::new(),
            }),
        );
    }
    if let Some(p_pr) = head.children.iter_mut().find_map(|node| match node {
        XmlNode::Element(p_pr) if local(p_pr) == "pPr" => Some(p_pr),
        _ => None,
    }) {
        if !has(p_pr, "rPr") && !next_marks.is_empty() {
            // `w:rPr` comes before a section break and a change of the
            // paragraph's properties.
            let before = p_pr
                .children
                .iter()
                .position(|node| {
                    matches!(node, XmlNode::Element(child) if matches!(local(child), "sectPr" | "pPrChange"))
                })
                .unwrap_or(p_pr.children.len());
            p_pr.children.insert(
                before,
                XmlNode::Element(XmlElement {
                    id: r_pr_id,
                    name: format!("{prefix}rPr"),
                    attributes: Vec::new(),
                    children: Vec::new(),
                }),
            );
        }
        if let Some(r_pr) = p_pr.children.iter_mut().find_map(|node| match node {
            XmlNode::Element(r_pr) if local(r_pr) == "rPr" => Some(r_pr),
            _ => None,
        }) {
            r_pr.children
                .retain(|node| !matches!(node, XmlNode::Element(mark) if is_change(mark)));
            // The changes come first in a mark's properties.
            r_pr.children.splice(0..0, next_marks);
        }
    }
    head.children.extend(moved);
    raw.rebuild_index_for_subtree(parent);
    Ok(())
}
