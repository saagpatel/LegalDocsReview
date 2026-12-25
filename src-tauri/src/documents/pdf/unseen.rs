//! What a page of a PDF shows and its text does not hold, as far as the file tells.

use super::content;
use pdf_extract::{Document, ObjectId};
use serde::{Deserialize, Serialize};

/// Page numbers, from 1. Words inside a picture are not among it: nothing in the file tells them from
/// the rest of the picture.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
pub struct Unseen {
    /// Form fields, stamps, comments, signatures: everything that lies on top of a page but links.
    pub on_top: Vec<i32>,
    /// Pages that cannot be vouched for: text may be missing, read wrongly, or not shown.
    pub unsure: Vec<i32>,
}

/// `doc` holds the pages that were read, in the same order.
pub(super) fn look(doc: &Document) -> Unseen {
    let mut unseen = Unseen::default();
    for (number, page) in doc.get_pages() {
        let on_top = has_something_on_top(doc, page);
        if on_top == Some(true) {
            unseen.on_top.push(number as i32);
        }
        if on_top.is_none() || content::page(doc, page).is_none() {
            unseen.unsure.push(number as i32);
        }
    }
    unseen
}

/// `None` when that cannot be looked at. An object that is missing may be one the library could not
/// read, so it does not count as nothing.
fn has_something_on_top(doc: &Document, page: ObjectId) -> Option<bool> {
    let Ok(list) = doc.get_dictionary(page).ok()?.get(b"Annots") else { return Some(false) };
    let (_, list) = doc.dereference(list).ok()?;
    if list.is_null() {
        return Some(false);
    }
    let mut something = false;
    for item in list.as_array().ok()? {
        let (_, item) = doc.dereference(item).ok()?;
        if item.is_null() {
            continue;
        }
        let item = item.as_dict().ok()?;
        let (_, kind) = doc.dereference(item.get(b"Subtype").ok()?).ok()?;
        // A link shows nothing of its own, unless it brings a drawing.
        something |= kind.as_name().ok()? != b"Link" || item.has(b"AP");
    }
    Some(something)
}
