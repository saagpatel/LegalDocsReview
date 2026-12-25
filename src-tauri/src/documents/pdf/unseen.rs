//! What a page of a PDF shows and its text does not hold, as far as the file tells.

use pdf_extract::xref::XrefEntry;
use pdf_extract::{Document, ObjectId, ObjectStream};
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

/// `doc` holds the pages that were read, in the same order.
pub(super) fn look(doc: &Document) -> Unseen {
    let mut unseen = Unseen::default();
    let mut fonts = content::Fonts::new();
    let as_a_whole = has_one_version(doc) && has_no_xfa(doc) == Some(true);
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

/// A changed PDF can keep an older version of an object in an object stream. The library takes one of
/// them without asking which is in force. So the file's own list must name, for each object in such a
/// stream, that very stream.
fn has_one_version(doc: &Document) -> bool {
    let streams = doc.objects.iter().filter_map(|(id, object)| Some((id, object.as_stream().ok()?)));
    streams.filter(|(_, stream)| stream.dict.type_is(b"ObjStm")).all(|(id, stream)| {
        let listed = |number| matches!(doc.reference_table.get(number), Some(XrefEntry::Compressed { container, .. }) if *container == id.0);
        ObjectStream::new(&mut stream.clone()).is_ok_and(|inside| inside.objects.keys().all(|(number, _)| listed(*number)))
    })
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
    use crate::testsupport::pdfgen::{build_pdf_edited, update};

    fn two_pages(edit: impl FnOnce(&mut Vec<String>)) -> Vec<u8> {
        build_pdf_edited(&[vec!["Rent 1,450".to_string()], vec!["Two".to_string()]], edit)
    }

    #[test]
    fn no_page_is_vouched_for_when_an_object_has_two_versions() {
        let unsure = |doc: &Document| look(doc).unsure;
        let page = |rent: u32| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {rent} 0 R >>");
        let new_rent = "BT /F1 10 Tf 1 0 0 1 50 750 Tm (Rent 9,450) Tj ET";
        let new_rent = format!("<< /Length {} >>\nstream\n{new_rent}\nendstream", new_rent.len());
        let once = update(&two_pages(|objects| objects.push(new_rent)), 9, 4, &page(5));
        let doc = Document::load_mem(&once).unwrap();
        assert_eq!(unsure(&doc), [0; 0], "in one object stream only");
        let twice = update(&once, 11, 4, &page(8));
        assert_eq!(unsure(&Document::load_mem(&twice).unwrap()), [1, 2]);
        // The version in force stands outside of the stream.
        let mut outside = doc.clone();
        outside.reference_table.insert(4, XrefEntry::Normal { offset: 9, generation: 0 });
        assert_eq!(unsure(&outside), [1, 2]);
    }

    #[test]
    fn no_page_of_an_xfa_form_is_vouched_for() {
        for (form, unsure) in [("<< /Fields [] >>", vec![]), ("null", vec![]), ("<< /Fields [] /XFA (form) >>", vec![1, 2]), ("99 0 R", vec![1, 2])] {
            let pdf = two_pages(|objects| objects[0] = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm {form} >>"));
            assert_eq!(look(&Document::load_mem(&pdf).unwrap()).unsure, unsure, "{form}");
        }
    }
}
