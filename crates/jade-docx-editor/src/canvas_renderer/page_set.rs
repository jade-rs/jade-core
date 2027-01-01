//! A set of page numbers.

/// Kept as a sorted list: an edit near the front of a document marks every
/// page after it on each keystroke, and a tree of them is slow to build and to
/// drop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageSet(Vec<usize>);

impl PageSet {
    pub(super) fn contains(&self, page: &usize) -> bool {
        self.0.binary_search(page).is_ok()
    }

    /// Whether `page` was not in the set yet.
    pub(super) fn insert(&mut self, page: usize) -> bool {
        let place = self.0.binary_search(&page);
        if let Err(at) = place {
            self.0.insert(at, page);
        }
        place.is_err()
    }

    pub(super) fn first(&self) -> Option<&usize> {
        self.0.first()
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, usize> {
        self.0.iter()
    }
}

impl FromIterator<usize> for PageSet {
    fn from_iter<I: IntoIterator<Item = usize>>(pages: I) -> Self {
        let mut pages: Vec<_> = pages.into_iter().collect();
        pages.sort_unstable();
        pages.dedup();
        Self(pages)
    }
}

impl<const N: usize> From<[usize; N]> for PageSet {
    fn from(pages: [usize; N]) -> Self {
        pages.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::PageSet;

    #[test]
    fn each_page_is_in_it_once_and_in_order() {
        let mut pages = PageSet::from([5, 2, 5, 9]);
        assert!(pages.insert(3) && pages.insert(1) && pages.insert(12));
        assert!(!pages.insert(5));
        assert_eq!(
            pages.iter().copied().collect::<Vec<_>>(),
            [1, 2, 3, 5, 9, 12]
        );
        assert_eq!((pages.first(), pages.len()), (Some(&1), 6));
        assert!(pages.contains(&9) && !pages.contains(&4));
    }
}
