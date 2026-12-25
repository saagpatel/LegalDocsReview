//! Test-only helpers. Every PDF made here is made up, none comes from a real agreement.

pub(crate) mod contracts;
pub(crate) mod mock_ollama;
pub(crate) mod pdfgen;
pub(crate) mod synth;

use crate::db::{documents, pages, Database};

/// Put a synthetic PDF through the real extraction path and store its pages, like an upload.
/// Every call gets a folder of its own, so tests that run at the same time never share a file.
/// Returns the document id.
pub(crate) fn ingest(db: &Database, tag: &str, lines: &[Vec<String>], contract_type: &str) -> String {
    ingest_pdf(db, tag, &pdfgen::build_pdf(lines), contract_type)
}

pub(crate) fn ingest_pdf(db: &Database, tag: &str, pdf: &[u8], contract_type: &str) -> String {
    let dir = tempfile::Builder::new()
        .prefix(&format!("ldr-test-{tag}-"))
        .tempdir()
        .unwrap()
        .keep();
    let path = dir.join("contract.pdf");
    std::fs::write(&path, pdf).unwrap();
    let extracted = crate::documents::pdf::extract_text(&path).unwrap();
    let conn = db.conn.lock().unwrap();
    let doc = documents::insert(
        &conn,
        &documents::CreateDocument {
            filename: "contract.pdf".into(),
            original_path: path.to_string_lossy().to_string(),
            stored_path: path.to_string_lossy().to_string(),
            file_hash: crate::documents::compute_file_hash(&path).unwrap(),
            file_size: std::fs::metadata(&path).unwrap().len() as i64,
            contract_type: contract_type.into(),
        },
    )
    .unwrap();
    pages::store_extraction(&conn, &doc.id, &extracted.text, extracted.page_count, &extracted.pages).unwrap();
    doc.id
}
