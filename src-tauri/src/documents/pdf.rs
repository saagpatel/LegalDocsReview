use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

pub struct PdfExtractionResult {
    pub text: String,
    pub page_count: i32,
    /// Cleaned text of each page, in order. Page 1 is `pages[0]`. A page with no text (a scan inside
    /// a normal PDF) is an empty string, so page numbers still match the PDF.
    pub pages: Vec<String>,
}

/// The PDF library whose failures are remembered. A failure is only trusted for the library that
/// produced it, so a newer library tries the same file again. A test checks this against Cargo.lock.
pub const READER_VERSION: &str = "pdf-extract 0.7.12";

/// Read a PDF on a blocking thread. The PDF library asserts on some files (a font with an unusual
/// encoding, odd colour spaces, a page with no MediaBox); that panic ends this read and comes back
/// as an ordinary error. It does not cover a file that makes the library recurse until the process
/// aborts, or one that never finishes.
pub async fn read_blocking(path: PathBuf) -> AppResult<PdfExtractionResult> {
    match tauri::async_runtime::spawn_blocking(move || extract_text(&path)).await {
        Ok(result) => result,
        Err(_) => Err(AppError::PdfExtraction(
            "The PDF reader crashed on this file. It may use features the reader does not support.".into(),
        )),
    }
}

pub fn extract_text(path: &Path) -> AppResult<PdfExtractionResult> {
    let bytes = std::fs::read(path)?;
    extract_from_bytes(&bytes)
}

/// The page count the PDF's own page tree declares.
fn declared_page_count(doc: &pdf_extract::Document) -> Option<i64> {
    let catalog = doc.catalog().ok()?;
    let tree = catalog.get(b"Pages").ok()?.as_reference().ok()?;
    doc.get_dictionary(tree).ok()?.get(b"Count").ok()?.as_i64().ok()
}

fn extract_from_bytes(bytes: &[u8]) -> AppResult<PdfExtractionResult> {
    let raw_pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
        .map_err(|e| AppError::PdfExtraction(format!("Failed to read the PDF: {e}")))?;

    // The library drops objects it cannot read and numbers the pages it finds from 1, so a damaged
    // page would shift every page after it. Only a read that matches the page tree is trusted.
    let doc = pdf_extract::Document::load_mem(bytes)
        .map_err(|e| AppError::PdfExtraction(format!("Failed to read the PDF: {e}")))?;
    let found = doc.get_pages().len();
    let declared = declared_page_count(&doc);
    if raw_pages.len() != found || declared.is_some_and(|d| d != raw_pages.len() as i64) {
        return Err(AppError::PdfExtraction(format!(
            "Not every page of this PDF could be read ({} read, {} in the page tree, {} declared), so page numbers would be wrong.",
            raw_pages.len(),
            found,
            declared.map_or("no".to_string(), |d| d.to_string())
        )));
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
        page_count: pages.len() as i32,
        pages,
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
        assert_eq!(got.page_count, 3);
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
        assert_eq!(got.page_count, 3);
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
        let err = tauri::async_runtime::block_on(read_blocking(path.clone())).err().expect("must fail, not panic");
        assert!(err.to_string().contains("crashed"), "{err}");
        // A second read still works: nothing is left broken.
        assert!(tauri::async_runtime::block_on(read_blocking(path)).is_err());
    }

    #[test]
    fn a_page_the_library_cannot_see_is_an_error_not_a_shift_of_page_numbers() {
        let mut pdf = crate::testsupport::pdfgen::build_pdf(&[lines("One", 2), lines("Two", 2), lines("Three", 2)]);
        // Page 2 loses its /Type (same length, so the file stays valid): the page iterator skips
        // it and would number "Three" as page 2.
        let marker = b"/Type /Page /Parent";
        let first = pdf.windows(marker.len()).position(|w| w == marker).unwrap();
        let second = first + 1 + pdf[first + 1..].windows(marker.len()).position(|w| w == marker).unwrap();
        pdf[second..second + 5].copy_from_slice(b"/Tyxe");
        let err = extract_from_bytes(&pdf).err().expect("must not return two pages for three");
        assert!(err.to_string().contains("Not every page"), "{err}");
    }

    #[test]
    fn the_reader_version_names_the_library_in_cargo_lock() {
        let lock = include_str!("../../Cargo.lock");
        assert!(
            lock.contains("name = \"pdf-extract\"\nversion = \"0.7.12\""),
            "the PDF library changed: update READER_VERSION so earlier failures are tried again"
        );
        assert_eq!(READER_VERSION, "pdf-extract 0.7.12");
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
