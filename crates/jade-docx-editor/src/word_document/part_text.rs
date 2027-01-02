//! The XML of a part.

use std::ops::Deref;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

/// The XML of a part, shared with the states that the undo history holds. The
/// body can take megabytes: text that nothing has touched since is told from
/// the shared copy without reading it.
#[derive(Clone, Debug, Default, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct PartText(Rc<String>);

impl PartialEq for PartText {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl PartialEq<str> for PartText {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<String> for PartText {
    fn eq(&self, other: &String) -> bool {
        *self.0 == *other
    }
}

impl Deref for PartText {
    type Target = String;

    fn deref(&self) -> &String {
        &self.0
    }
}

impl From<String> for PartText {
    fn from(text: String) -> Self {
        Self(Rc::new(text))
    }
}

impl From<&str> for PartText {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<PartText> for String {
    fn from(text: PartText) -> Self {
        Rc::unwrap_or_clone(text.0)
    }
}
