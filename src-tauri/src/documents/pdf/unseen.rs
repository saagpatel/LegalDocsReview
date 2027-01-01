//! What a page of a PDF shows and its text does not hold, as far as the file tells.

use pdf_extract::xref::XrefEntry;
use pdf_extract::{Document, Object, ObjectId, ObjectStream};
use serde::{Deserialize, Serialize};

use super::content;

/// Page numbers, from 1. Words inside a picture are not among it: nothing in the file tells them from
/// the rest of the picture.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
pub struct Unseen {
    /// Form fields, stamps, comments, signatures: everything that lies on top of a page but links.
    pub on_top: Vec<i32>,
    /// Pages that cannot be vouched for: text may be missing, read wrongly, or not shown.
    pub unsure: Vec<i32>,
}

/// `doc` holds the pages that were read, in the same order, and `bytes` are its file.
pub(super) fn look(doc: &Document, bytes: &[u8]) -> Unseen {
    let mut unseen = Unseen::default();
    let mut fonts = content::Fonts::new();
    let as_a_whole = is_as_listed(doc, bytes) && has_no_xfa(doc) == Some(true);
    for (number, page) in doc.get_pages() {
        let on_top = has_something_on_top(doc, page);
        if on_top == Some(true) {
            unseen.on_top.push(number as i32);
        }
        if on_top.is_none() || !as_a_whole || content::page(doc, page, &mut fonts).is_none() {
            unseen.unsure.push(number as i32);
        }
    }
    unseen
}

/// A changed PDF can keep older versions of its objects, and the library may load one of them. So what
/// was loaded must be what the file's own list names, each object in its place.
fn is_as_listed(doc: &Document, bytes: &[u8]) -> bool {
    let listed = &doc.reference_table;
    let loaded = listed.entries.iter().all(|(number, entry)| match entry {
        XrefEntry::Normal { generation, .. } => doc.objects.contains_key(&(*number, *generation)),
        _ => true,
    });
    let mut packed = doc.objects.iter().filter_map(|(id, object)| Some((id, object.as_stream().ok()?))).filter(|(_, stream)| stream.dict.has_type(b"ObjStm"));
    let packed = packed.all(|(id, stream)| {
        let here = |number| matches!(listed.get(number), Some(XrefEntry::Compressed { container, .. }) if *container == id.0);
        // Of two objects with one number in a stream only one is left.
        let all_of = |inside: &ObjectStream| stream.dict.get(b"N").and_then(Object::as_i64).is_ok_and(|count| count == inside.objects.len() as i64);
        ObjectStream::new(&mut stream.clone()).is_ok_and(|inside| all_of(&inside) && inside.objects.keys().all(|(number, _)| here(*number)))
    });
    // The library reads a second list, named by /XRefStm, only for the last change of the file.
    let places = |word: &[u8]| bytes.windows(word.len()).enumerate().filter(|(_, found)| *found == word).map(|(at, _)| at).collect::<Vec<_>>();
    let second_list = match places(b"/XRefStm")[..] {
        [] => true,
        [only] => places(b"startxref").iter().filter(|at| **at > only).count() == 1,
        _ => false,
    };
    loaded && packed && second_list
}

/// An XFA form can show other pages than those in the file. `None` when that cannot be looked at.
fn has_no_xfa(doc: &Document) -> Option<bool> {
    let Ok(form) = doc.catalog().ok()?.get(b"AcroForm") else { return Some(true) };
    let (_, form) = doc.dereference(form).ok()?;
    Some(form.is_null() || !form.as_dict().ok()?.has(b"XFA"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::pdfgen::{build_pdf_edited, hybrid_update, update};

    fn two_pages(edit: impl FnOnce(&mut Vec<String>)) -> Vec<u8> {
        build_pdf_edited(&[vec!["Rent 1,450".to_string()], vec!["Two".to_string()]], edit)
    }

    #[test]
    fn no_page_is_vouched_for_when_another_version_of_an_object_may_be_loaded() {
        let unsure = |pdf: &[u8]| look(&Document::load_mem(pdf).unwrap(), pdf).unsure;
        let page = |rent: u32| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {rent} 0 R >>");
        let new_rent = "BT /F1 10 Tf 1 0 0 1 50 750 Tm (Rent 9,450) Tj ET";
        let new_rent = format!("<< /Length {} >>\nstream\n{new_rent}\nendstream", new_rent.len());
        let first = two_pages(|objects| objects.push(new_rent));
        let once = update(&first, 9, 4, &page(8));
        let nothing = "<< /Nothing true >>";
        for good in [&first, &once, &hybrid_update(&first, 9, 11, nothing)] {
            assert_eq!(unsure(good), [0; 0]);
        }
        // The new page in a second object stream.
        assert_eq!(unsure(&update(&once, 11, 4, &page(5))), [1, 2]);
        // The new page in a second list, also when the file was changed again.
        let hybrid = hybrid_update(&first, 9, 4, &page(8));
        for old in [update(&hybrid, 11, 13, nothing), hybrid_update(&hybrid, 11, 13, nothing), hybrid] {
            let doc = Document::load_mem(&old).unwrap();
            assert_eq!(doc.get_dictionary((4, 0)).unwrap().get(b"Contents").unwrap().as_reference().unwrap(), (5, 0), "the old page is loaded");
            assert_eq!(unsure(&old), [1, 2]);
        }

        let doc = Document::load_mem(&once).unwrap();
        let after = |change: &dyn Fn(&mut Document)| {
            let mut doc = doc.clone();
            change(&mut doc);
            look(&doc, &once).unsure
        };
        // The version in force stands outside of the stream.
        assert_eq!(after(&|doc| doc.reference_table.insert(4, XrefEntry::Normal { offset: 9, generation: 0 })), [1, 2]);
        // An entry leads to an object with another number, or of another generation.
        assert_eq!(after(&|doc| doc.reference_table.insert(50, XrefEntry::Normal { offset: 9, generation: 0 })), [1, 2]);
        assert_eq!(after(&|doc| doc.reference_table.insert(5, XrefEntry::Normal { offset: 9, generation: 1 })), [1, 2]);
        // The stream holds the page twice.
        let twice = |doc: &mut Document| {
            let index = format!("4 0 4 {} ", page(5).len());
            let stream = doc.get_object_mut((9, 0)).unwrap().as_stream_mut().unwrap();
            stream.dict.set("N", 2);
            stream.dict.set("First", index.len() as i64);
            stream.set_content([index, page(5), page(8)].concat().into_bytes());
        };
        assert_eq!(after(&twice), [1, 2]);
    }

    #[test]
    fn no_page_of_an_xfa_form_is_vouched_for() {
        for (form, unsure) in [("<< /Fields [] >>", vec![]), ("null", vec![]), ("<< /Fields [] /XFA (form) >>", vec![1, 2]), ("99 0 R", vec![1, 2])] {
            let pdf = two_pages(|objects| objects[0] = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm {form} >>"));
            assert_eq!(look(&Document::load_mem(&pdf).unwrap(), &pdf).unsure, unsure, "{form}");
        }
    }
}
