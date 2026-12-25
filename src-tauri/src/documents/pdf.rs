use std::path::Path;

use crate::error::{AppError, AppResult};

pub struct PdfExtractionResult {
    pub text: String,
    pub page_count: i32,
    /// Cleaned text of each page, in order. Page 1 is `pages[0]`. A page with no text (a scan inside
    /// a normal PDF) is an empty string, so page numbers still match the PDF.
    pub pages: Vec<String>,
}

/// Read a PDF on a thread of its own. The PDF library asserts on some files (a font with an
/// unusual encoding, odd colour spaces, a page with no MediaBox); the panic ends that thread, not
/// the app, and comes back as an ordinary error.
pub fn extract_text_guarded(path: &Path) -> AppResult<PdfExtractionResult> {
    let owned = path.to_path_buf();
    let handle = std::thread::Builder::new()
        .name("pdf-extract".to_string())
        .spawn(move || extract_text(&owned))
        .map_err(|e| AppError::PdfExtraction(format!("Could not start the PDF reader: {e}")))?;
    match handle.join() {
        Ok(result) => result,
        Err(_) => Err(AppError::PdfExtraction(
            "The PDF reader crashed on this file. It may use features the reader does not support.".into(),
        )),
    }
}

pub fn extract_text(path: &Path) -> AppResult<PdfExtractionResult> {
    let bytes = std::fs::read(path)?;
    extract_from_bytes(&bytes, path)
}

fn extract_from_bytes(bytes: &[u8], path: &Path) -> AppResult<PdfExtractionResult> {
    let raw_pages = pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| {
        AppError::PdfExtraction(format!("Failed to extract text from {}: {}", path.display(), e))
    })?;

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
        let got = extract_from_bytes(&pdf, Path::new("t.pdf")).unwrap();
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
        let got = extract_from_bytes(&pdf, Path::new("t.pdf")).unwrap();
        assert_eq!(got.page_count, 3);
        assert_eq!(got.pages[1], "");
    }

    #[test]
    fn the_joined_text_skips_a_blank_page_in_the_middle_and_keeps_the_page_count() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[lines("One", 2), vec![], lines("Three", 2)]);
        let got = extract_from_bytes(&pdf, Path::new("t.pdf")).unwrap();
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
        let err = extract_text_guarded(&path).err().expect("must fail, not panic");
        assert!(err.to_string().contains("crashed"), "{err}");
        // Whatever happens inside the reader, this thread and its locks are fine.
        assert!(extract_text_guarded(&path).is_err());
    }

    #[test]
    fn a_pdf_with_no_text_is_an_ocr_error() {
        let pdf = crate::testsupport::pdfgen::build_pdf(&[vec![], vec![]]);
        assert!(extract_from_bytes(&pdf, Path::new("t.pdf")).is_err());
    }

    #[test]
    fn test_extract_nonexistent_file() {
        let result = extract_text(Path::new("/nonexistent/file.pdf"));
        assert!(result.is_err());
    }
}
