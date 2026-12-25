mod fonts;
pub(crate) mod helper;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pdf_extract::{Document, MediaBox, Object, ObjectId, OutputDev, OutputError, PlainTextOutput, Transform};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct PdfExtractionResult {
    pub text: String,
    /// `None` when the page numbers cannot be trusted: no count is stored then.
    pub page_count: Option<i32>,
    /// Cleaned text of each page, in order. Page 1 is `pages[0]`. A page with no text (a scan inside
    /// a normal PDF) is an empty string, so page numbers still match the PDF. Empty when the page
    /// numbers cannot be trusted (see `walk_page_tree`): the text is still there, the pages are not.
    pub pages: Vec<String>,
    /// What the pages show and `pages` does not hold. Empty without pages.
    #[serde(default)]
    pub unseen: Unseen,
}

/// Page numbers, from 1, with something on them that is not in the text. Text inside a picture is
/// not among it: nothing in the file tells it from other pictures.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
pub struct Unseen {
    /// Form fields, stamps, comments, signatures: everything that lies on top of a page but links.
    pub on_top: Vec<i32>,
    /// Letters whose font does not say for sure which letters they are.
    pub nameless: Vec<i32>,
    /// What lies on top cannot be looked at.
    pub unchecked: Vec<i32>,
}

/// The reader whose failures are remembered: the PDF library version plus our own page-walk logic
/// version. A failure is only trusted for the reader that produced it, so a newer library, or a
/// change to how pages are checked (bump the "page walk" number), tries the same file again. A test
/// checks the library version against Cargo.lock.
pub const READER_VERSION: &str = "pdf-extract 0.7.12, page walk 1";

/// What a person sees when the PDF library asserts on a file (a font with an unusual encoding, odd
/// colour spaces, a page with no MediaBox).
const CRASHED: &str = "The PDF reader crashed on this file. It may use features the reader does not support.";

/// Read a PDF in a helper process, waiting for it on a blocking thread. A file that ends its reader,
/// takes too long or takes too much memory comes back as an ordinary error. When this future is
/// dropped, the helper is stopped.
pub async fn read_blocking(path: PathBuf) -> AppResult<PdfExtractionResult> {
    struct StopOnDrop(Arc<AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let _stop = StopOnDrop(cancelled.clone());
    match tauri::async_runtime::spawn_blocking(move || helper::read(&path, &cancelled)).await {
        Ok(result) => result,
        // The app's own side failed, not the file.
        Err(_) => Err(std::io::Error::other(helper::NOT_SAFE).into()),
    }
}

/// The same for tests that are not async.
#[cfg(test)]
pub fn extract_text(path: &Path) -> AppResult<PdfExtractionResult> {
    helper::read(path, &AtomicBool::new(false))
}

/// Only the helper calls this: a file can end the process that reads it.
fn read_in_this_process(path: &Path) -> AppResult<PdfExtractionResult> {
    let bytes = std::fs::read(path)?;
    extract_from_bytes(&bytes)
}

/// Count the pages by walking the page tree from the root, following /Kids. `Err` means the page
/// numbers cannot be trusted: a child that cannot be resolved, one that is neither a Page nor a
/// Pages node (the PDF library skips a page without /Type and numbers the rest from 1, which would
/// shift every later page), or a tree that loops or nests too deep. The /Count entries are not
/// used: a wrong one does not make a healthy PDF unreadable.
fn walk_page_tree(doc: &pdf_extract::Document) -> Result<usize, String> {
    const MAX_DEPTH: usize = 64;
    let catalog = doc.catalog().map_err(|_| "no catalog".to_string())?;
    let root = catalog
        .get(b"Pages")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(|| "no page tree".to_string())?;
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![(root, 0usize)];
    let mut pages = 0usize;
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH || !seen.insert(id) {
            return Err("the page tree loops or nests too deep".to_string());
        }
        let node = doc.get_dictionary(id).map_err(|_| "a page tree entry cannot be read".to_string())?;
        let kind = node.get(b"Type").ok().and_then(|t| t.as_name().ok()).unwrap_or(&b""[..]);
        match kind {
            b"Page" => pages += 1,
            b"Pages" => {
                let kids = node
                    .get(b"Kids")
                    .ok()
                    .and_then(|k| k.as_array().ok())
                    .ok_or_else(|| "a page tree node has no list of children".to_string())?;
                for kid in kids {
                    match kid {
                        Object::Reference(r) => stack.push((*r, depth + 1)),
                        _ => return Err("a page tree child is not a reference".to_string()),
                    }
                }
            }
            _ => return Err("a page tree entry is neither a page nor a page tree".to_string()),
        }
    }
    Ok(pages)
}

/// Takes the text of a page like the library's own `extract_text`, and notices letters that come
/// without a name.
struct PageReader<'a> {
    text: PlainTextOutput<&'a mut String>,
    nameless: bool,
}

impl OutputDev for PageReader<'_> {
    fn begin_page(&mut self, page: u32, media_box: &MediaBox, art_box: Option<(f64, f64, f64, f64)>) -> Result<(), OutputError> {
        self.text.begin_page(page, media_box, art_box)
    }
    fn end_page(&mut self) -> Result<(), OutputError> {
        self.text.end_page()
    }
    fn output_character(&mut self, place: &Transform, width: f64, spacing: f64, size: f64, letter: &str) -> Result<(), OutputError> {
        self.nameless |= is_nameless(letter);
        self.text.output_character(place, width, spacing, size, letter)
    }
    fn begin_word(&mut self) -> Result<(), OutputError> {
        self.text.begin_word()
    }
    fn end_word(&mut self) -> Result<(), OutputError> {
        self.text.end_word()
    }
    fn end_line(&mut self) -> Result<(), OutputError> {
        self.text.end_line()
    }
}

/// Whether anything but a link lies on top of the page. `None` when that cannot be looked at.
fn has_something_on_top(doc: &Document, page: ObjectId) -> Option<bool> {
    let page = doc.get_dictionary(page).ok()?;
    // An entry that is null, or leads to an object the file does not have, counts as none.
    let Some(list) = fonts::entry(doc, page, b"Annots") else { return Some(false) };
    let mut something = false;
    for on_top in list.as_array().ok()? {
        let Ok((_, on_top)) = doc.dereference(on_top) else { continue };
        if !on_top.is_null() {
            let kind = fonts::entry(doc, on_top.as_dict().ok()?, b"Subtype")?.as_name().ok()?;
            something |= kind != b"Link";
        }
    }
    Some(something)
}

/// A letter that nobody can tell from another one: none at all, a sign no font draws, or one from the
/// range that means what each font likes. The two bullets of the Symbol fonts are known.
fn is_nameless(letter: &str) -> bool {
    let odd = |c: char| match c {
        '\t' | '\n' | '\r' | '\u{F0A7}' | '\u{F0B7}' => false,
        '\u{FFFD}' | '\u{E000}'..='\u{F8FF}' => true,
        c => c.is_control(),
    };
    letter.is_empty() || letter.contains(odd)
}

/// The text of every page the library sees, and what is not in it.
fn read_pages(bytes: &[u8]) -> Result<(Vec<String>, Unseen), OutputError> {
    let mut doc = Document::load_mem(bytes)?;
    if doc.is_encrypted() {
        doc.decrypt("")?;
    }
    let (mut texts, mut unseen) = (Vec::new(), Unseen::default());
    for (number, page) in doc.get_pages() {
        let mut text = String::new();
        let mut reader = PageReader { text: PlainTextOutput::new(&mut text), nameless: false };
        // As the library does it: a page that fails ends the reading, and the counts then differ.
        if pdf_extract::output_doc_page(&doc, &mut reader, number).is_err() {
            break;
        }
        if reader.nameless || !fonts::all_trusted(&doc, page) {
            unseen.nameless.push(number as i32);
        }
        match has_something_on_top(&doc, page) {
            Some(true) => unseen.on_top.push(number as i32),
            Some(false) => {}
            None => unseen.unchecked.push(number as i32),
        }
        texts.push(text);
    }
    Ok((texts, unseen))
}

fn extract_from_bytes(bytes: &[u8]) -> AppResult<PdfExtractionResult> {
    let (raw_pages, unseen) = read_pages(bytes)
        .map_err(|e| AppError::PdfExtraction(format!("Failed to read the PDF: {e}")))?;
    let doc = pdf_extract::Document::load_mem(bytes)
        .map_err(|e| AppError::PdfExtraction(format!("Failed to read the PDF: {e}")))?;

    // Page numbers are trusted only when the library saw exactly the pages the page tree lists.
    // Otherwise the document still gets its text, as before, but without pages.
    let tree = walk_page_tree(&doc);
    let trusted = tree.as_ref().is_ok_and(|n| *n == raw_pages.len());

    if !trusted {
        let full = pdf_extract::extract_text_from_mem(bytes)
            .map_err(|e| AppError::PdfExtraction(format!("Failed to read the PDF: {e}")))?;
        let text = clean_text(&full);
        if text.trim().is_empty() {
            return Err(AppError::PdfExtraction(
                "PDF contains no extractable text. It may be a scanned document requiring OCR.".into(),
            ));
        }
        return Ok(PdfExtractionResult { text, page_count: None, pages: Vec::new(), unseen: Unseen::default() });
    }

    let pages: Vec<String> = raw_pages.iter().map(|p| clean_text(p)).collect();

    if pages.iter().all(|p| p.trim().is_empty()) {
        return Err(AppError::PdfExtraction(
            "PDF contains no extractable text. It may be a scanned document requiring OCR.".into(),
        ));
    }

    let text = pages
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");

    Ok(PdfExtractionResult {
        text,
        page_count: Some(pages.len() as i32),
        pages,
        unseen,
    })
}

fn clean_text(text: &str) -> String {
    text.lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_text() {
        let input = "  Hello  \n\n  World  \n   \n  Test  ";
        let result = clean_text(input);
        assert_eq!(result, "Hello\nWorld\nTest");
    }

    fn lines(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix} line {i}")).collect()
    }

    #[test]
    fn page_text_round_trips_per_page() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[
            lines("Alpha", 3),
            lines("Bravo", 4),
            lines("Charlie", 2),
        ]);
        let got = extract_from_bytes(&pdf).unwrap();
        assert_eq!(got.page_count, Some(3));
        assert_eq!(got.pages.len(), 3);
        assert_eq!(got.pages[0], "Alpha line 0\nAlpha line 1\nAlpha line 2");
        assert!(got.pages[1].starts_with("Bravo line 0") && got.pages[1].ends_with("Bravo line 3"));
        assert!(!got.pages[2].contains("Bravo"));
        assert!(got.text.contains("Alpha line 2\nBravo line 0"));
    }

    #[test]
    fn page_count_is_the_real_count_even_with_an_empty_page() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[lines("One", 2), vec![], lines("Three", 2)]);
        let got = extract_from_bytes(&pdf).unwrap();
        assert_eq!(got.page_count, Some(3));
        assert_eq!(got.pages[1], "");
    }

    #[test]
    fn the_joined_text_skips_a_blank_page_in_the_middle_and_keeps_the_page_count() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[lines("One", 2), vec![], lines("Three", 2)]);
        let got = extract_from_bytes(&pdf).unwrap();
        assert_eq!(got.text, "One line 0\nOne line 1\nThree line 0\nThree line 1");
        assert_eq!(got.pages.len(), 3);
    }

    #[test]
    fn a_pdf_that_makes_the_library_panic_is_an_error_not_a_crash() {
        let mut pdf = crate::testsupport::pdfgen::build_pdf(&[lines("One", 2)]);
        // A simple font with an encoding the library does not know: today it asserts.
        let at = pdf.windows(15).position(|w| w == b"WinAnsiEncoding").unwrap();
        pdf[at..at + 15].copy_from_slice(b"FooBarBazEncodi");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.pdf");
        std::fs::write(&path, &pdf).unwrap();
        let err = tauri::async_runtime::block_on(read_blocking(path.clone())).expect_err("must fail, not panic");
        assert!(err.to_string().contains("crashed"), "{err}");
        // A second read still works: nothing is left broken.
        assert!(tauri::async_runtime::block_on(read_blocking(path)).is_err());
    }

    fn three_pages() -> Vec<u8> {
        crate::testsupport::pdfgen::build_pdf(&[lines("One", 2), lines("Two", 2), lines("Three", 2)])
    }

    #[test]
    fn a_page_without_type_gives_the_text_but_no_pages() {
        let mut pdf = three_pages();
        // Page 2 loses its /Type (same length, so the file stays valid): the library skips it and
        // would number "Three" as page 2.
        let marker = b"/Type /Page /Parent";
        let first = pdf.windows(marker.len()).position(|w| w == marker).unwrap();
        let second = first + 1 + pdf[first + 1..].windows(marker.len()).position(|w| w == marker).unwrap();
        pdf[second..second + 5].copy_from_slice(b"/Tyxe");
        let got = extract_from_bytes(&pdf).unwrap();
        assert!(got.pages.is_empty(), "page numbers cannot be trusted here");
        assert!(got.text.contains("One line 0"));
        assert_eq!(got.page_count, None);
    }

    #[test]
    fn a_wrong_count_does_not_make_a_healthy_pdf_unreadable() {
        let mut pdf = three_pages();
        let at = pdf.windows(8).position(|w| w == b"/Count 3").unwrap();
        pdf[at + 7] = b'2';
        let got = extract_from_bytes(&pdf).unwrap();
        assert_eq!(got.pages.len(), 3);
        assert_eq!(got.page_count, Some(3));
    }

    #[test]
    fn a_missing_count_does_not_matter_either() {
        let mut pdf = three_pages();
        let at = pdf.windows(6).position(|w| w == b"/Count").unwrap();
        pdf[at..at + 6].copy_from_slice(b"/Cxunt");
        assert_eq!(extract_from_bytes(&pdf).unwrap().pages.len(), 3);
    }

    #[test]
    fn what_a_page_shows_and_the_text_does_not_hold_is_told() {
        use crate::testsupport::pdfgen::{build_pdf, build_pdf_edited, put_on_top, write_nameless};
        let pages = [lines("One", 2), lines("Two", 2)];
        assert_eq!(extract_from_bytes(&build_pdf(&pages)).unwrap().unseen, Unseen::default());
        let field = extract_from_bytes(&build_pdf_edited(&pages, |objects| put_on_top(objects, 1, "/Subtype /Widget /FT /Tx /T (rent) /V (1,450)"))).unwrap();
        assert!(!field.text.contains("1,450"));
        assert_eq!(field.unseen, Unseen { on_top: vec![2], ..Default::default() });
        let link = extract_from_bytes(&build_pdf_edited(&pages, |objects| put_on_top(objects, 1, "/Subtype /Link"))).unwrap();
        assert_eq!(link.unseen, Unseen::default());
        let nameless = extract_from_bytes(&build_pdf_edited(&pages, |objects| write_nameless(objects, 0))).unwrap();
        assert_eq!(nameless.pages[0], "One line 0\nOne line 1", "the letters are gone from the text");
        assert_eq!(nameless.unseen, Unseen { nameless: vec![1], ..Default::default() });
    }

    #[test]
    fn a_font_that_does_not_say_its_letters_is_told() {
        use crate::testsupport::pdfgen::{build_pdf_edited, write_in_font};
        let nameless = |font: &str| {
            let pdf = build_pdf_edited(&[lines("One", 2)], |objects| write_in_font(objects, 0, font, "(AB) Tj"));
            extract_from_bytes(&pdf).unwrap().unseen.nameless
        };
        let font = |kind: &str, rest: &str| format!("<< /Type /Font /Subtype /{kind} /BaseFont /Odd /FirstChar 65 /LastChar 66 /Widths [500 500] {rest} >>");
        let embedded = "/FontDescriptor << /Type /FontDescriptor /FontName /Odd /Flags 4 /FontFile2 5 0 R >>";
        for (told, font) in [
            (true, font("Type1", "/Encoding << /Differences [65 /g1 /g2] >>")),
            (true, font("Type1", "/Encoding << /BaseEncoding /WinAnsiEncoding /Differences [65 /one /a0] >>")),
            (true, font("TrueType", embedded)),
            (false, font("Type1", "/Encoding << /Differences [65 /one /nine] >>")),
            (false, font("TrueType", &format!("/Encoding /WinAnsiEncoding {embedded}"))),
        ] {
            assert_eq!(nameless(&font), if told { vec![1] } else { vec![] }, "{font}");
        }
    }

    #[test]
    fn what_lies_on_top_is_looked_at_where_it_can_be() {
        use crate::testsupport::pdfgen::build_pdf_edited;
        let unseen = |list: &str| {
            let with = format!(" /Annots {list} /Contents ");
            let pdf = build_pdf_edited(&[lines("One", 2)], |objects| objects[3] = objects[3].replace(" /Contents ", &with));
            extract_from_bytes(&pdf).unwrap().unseen
        };
        for none in ["null", "[]", "99 0 R", "[99 0 R null]"] {
            assert_eq!(unseen(none), Unseen::default(), "{none}");
        }
        for odd in ["7", "[7]", "[<< /Type /Annot >>]"] {
            assert_eq!(unseen(odd), Unseen { unchecked: vec![1], ..Default::default() }, "{odd}");
        }
    }

    #[test]
    fn a_nested_page_tree_is_walked() {
        let pdf = crate::testsupport::pdfgen::build_pdf_nested(&[lines("One", 2), lines("Two", 2), lines("Three", 2)]);
        let got = extract_from_bytes(&pdf).unwrap();
        assert_eq!(got.pages.len(), 3);
        assert_eq!(got.pages[2], "Three line 0\nThree line 1");
    }

    #[test]
    fn the_reader_version_names_the_library_in_cargo_lock() {
        let lock = include_str!("../../Cargo.lock");
        assert!(
            lock.contains("name = \"pdf-extract\"\nversion = \"0.7.12\""),
            "the PDF library changed: update READER_VERSION so earlier failures are tried again"
        );
        assert!(READER_VERSION.starts_with("pdf-extract 0.7.12"));
    }

    #[test]
    fn a_pdf_with_no_text_is_an_ocr_error() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[vec![], vec![]]);
        assert!(extract_from_bytes(&pdf).is_err());
    }

    #[test]
    fn test_extract_nonexistent_file() {
        let result = extract_text(Path::new("/nonexistent/file.pdf"));
        assert!(result.is_err());
    }
}
