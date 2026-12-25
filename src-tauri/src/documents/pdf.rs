use std::path::Path;

use crate::error::{AppError, AppResult};

pub struct PdfExtractionResult {
    pub text: String,
    pub page_count: i32,
    /// Cleaned text of each page, in order. Page 1 is `pages[0]`.
    pub pages: Vec<String>,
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
