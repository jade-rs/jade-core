//! Word for Mac 16.118 wraps a whole page around a top-and-bottom drawing
//! placed on the page, also the paragraphs before the one it is anchored to.
//! When the anchor paragraph no longer fits on the page laid out that way, the
//! page keeps its first layout and the anchor starts the next one with its
//! drawing. So does the anchor of a drawing that may not overlap another and
//! has no room below it.
//!
//! Layout-only passes find these pages before the painted one. An anchor's
//! placement only moves on from reserved to next page, so the passes end.

use super::*;

enum Placement {
    /// The page is laid out around the drawings.
    Reserved(Vec<FloatExclusion>),
    /// The anchor paragraph leaves the page.
    NextPage,
}

struct AnchorPage {
    element: usize,
    page: usize,
    placement: Placement,
}

#[derive(Default)]
pub(super) struct PageDrawingWrap {
    document: std::rc::Weak<Document>,
    /// The document has drawings that can move a page's earlier text.
    needed: bool,
    /// The page the measuring passes stopped after.
    limit: Option<usize>,
    anchors: Vec<AnchorPage>,
    measuring: bool,
    /// The pass changed a placement; what it laid out after that is stale.
    changed: bool,
}

impl PageDrawingWrap {
    /// Returns whether the pages of `document` have to be measured. The
    /// placements of an unchanged document stay unless `relayout` is set.
    pub(super) fn start(
        &mut self,
        document: &Rc<Document>,
        limit: Option<usize>,
        relayout: bool,
    ) -> bool {
        let identity = Rc::downgrade(document);
        if !self.document.ptr_eq(&identity) {
            *self = Self {
                needed: document_may_wrap_pages(document),
                document: identity,
                ..Self::default()
            };
        } else if !relayout
            && self
                .limit
                .is_none_or(|measured| limit.is_some_and(|limit| limit <= measured))
        {
            return false;
        }
        self.anchors.clear();
        self.limit = limit;
        self.measuring = self.needed;
        self.needed
    }

    /// Ends one measuring pass; returns whether another has to follow.
    pub(super) fn finish_pass(&mut self) -> bool {
        self.measuring = std::mem::take(&mut self.changed);
        self.measuring
    }

    pub(super) fn is_measuring(&self) -> bool {
        self.measuring && !self.changed
    }

    /// Whether the running pass changed a placement.
    pub(super) fn is_stale(&self) -> bool {
        self.measuring && self.changed
    }

    /// Passes that run before [`Self::start`] must not see the pages of the
    /// document before an edit.
    pub(super) fn forget_other_documents(&mut self, document: &Rc<Document>) {
        if !self.document.ptr_eq(&Rc::downgrade(document)) {
            *self = Self::default();
        }
    }

    pub(super) fn exclusions(&self) -> impl Iterator<Item = PageFloatExclusion> + '_ {
        self.anchors.iter().flat_map(|anchor| {
            let bounds: &[FloatExclusion] = match &anchor.placement {
                Placement::Reserved(bounds) => bounds,
                Placement::NextPage => &[],
            };
            bounds.iter().map(|bounds| PageFloatExclusion {
                is_table: false,
                page_number: anchor.page,
                bounds: bounds.clone(),
            })
        })
    }

    pub(super) fn leaves_page(&self, element: usize, page: usize) -> bool {
        self.anchors.iter().any(|anchor| {
            anchor.element == element
                && anchor.page == page
                && matches!(anchor.placement, Placement::NextPage)
        })
    }

    /// Reserves room on `page` for the drawings that reach above the anchor
    /// paragraph `element`, whose text starts at `top` in a body that starts at
    /// `body_top`.
    pub(super) fn reserve(
        &mut self,
        element: usize,
        page: usize,
        body_top: f64,
        top: f64,
        drawings: Vec<FloatExclusion>,
    ) {
        let above: Vec<_> = drawings
            .into_iter()
            .filter(|bounds| bounds.top < top && bounds.bottom > body_top)
            .collect();
        if self.is_measuring()
            && !above.is_empty()
            && !self.anchors.iter().any(|anchor| anchor.element == element)
        {
            self.anchors.push(AnchorPage {
                element,
                page,
                placement: Placement::Reserved(above),
            });
            self.changed = true;
        }
    }

    /// Records the page the first line of `element` landed on.
    pub(super) fn landed(&mut self, element: usize, page: usize) {
        if !self.is_measuring() {
            return;
        }
        if let Some(anchor) = self.anchors.iter_mut().find(|anchor| {
            anchor.element == element
                && anchor.page < page
                && matches!(anchor.placement, Placement::Reserved(_))
        }) {
            anchor.placement = Placement::NextPage;
            self.changed = true;
        }
    }

    /// Sends the anchor paragraph `element` on from `page`.
    pub(super) fn leave(&mut self, element: usize, page: usize) {
        if !self.is_measuring() {
            return;
        }
        let anchor = self
            .anchors
            .iter_mut()
            .find(|anchor| anchor.element == element);
        match anchor {
            Some(anchor) if matches!(anchor.placement, Placement::NextPage) => return,
            Some(anchor) => {
                anchor.page = page;
                anchor.placement = Placement::NextPage;
            }
            None => self.anchors.push(AnchorPage {
                element,
                page,
                placement: Placement::NextPage,
            }),
        }
        self.changed = true;
    }
}

fn document_may_wrap_pages(document: &Document) -> bool {
    let moves_text = |layout: &RunImageLayout| {
        float_lookahead::page_top_bottom_drawing(layout)
            || layout.kind == RunImageKind::Floating
                && layout.wrap != WrapMode::None
                && layout.options().allow_overlap == Some(false)
    };
    document.body.as_ref().is_some_and(|body| {
        body.elements
            .iter()
            .filter_map(BodyElement::as_paragraph)
            .flat_map(|paragraph| &paragraph.runs)
            .any(|run| {
                run.image
                    .as_ref()
                    .is_some_and(|image| moves_text(&image.layout))
                    || run
                        .text_box
                        .as_ref()
                        .is_some_and(|text_box| moves_text(&text_box.layout))
            })
    })
}
