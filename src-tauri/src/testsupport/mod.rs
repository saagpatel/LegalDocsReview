//! Test-only helpers: synthetic PDFs, synthetic contracts and a mock Ollama server.
//! Every contract here is made up. None comes from a real agreement.

pub(crate) mod pdfgen;
pub(crate) mod contracts;
pub(crate) mod edits;
pub(crate) mod synth;
pub(crate) mod mock_ollama;

use crate::db::{documents, pages, Database};

/// Put a synthetic PDF through the real extraction path and store its pages, like an upload.
/// Returns the document id. The PDF stays in the temp directory named by `tag`.
pub(crate) fn ingest(db: &Database, tag: &str, lines: &[Vec<String>], contract_type: &str) -> String {
    let dir = std::env::temp_dir().join(format!("ldr-test-{}-{}", tag, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("contract.pdf");
    std::fs::write(&path, pdfgen::build_pdf(lines)).unwrap();
    let extracted = crate::documents::pdf::extract_text(&path).unwrap();
    let conn = db.conn.lock().unwrap();
    let doc = documents::insert(
        &conn,
        &documents::CreateDocument {
            filename: "contract.pdf".into(),
            original_path: path.to_string_lossy().to_string(),
            stored_path: path.to_string_lossy().to_string(),
            file_hash: format!("hash-{tag}"),
            file_size: 1,
            contract_type: contract_type.into(),
        },
    )
    .unwrap();
    documents::update_text(&conn, &doc.id, &extracted.text, extracted.page_count).unwrap();
    pages::replace(&conn, &doc.id, &extracted.pages).unwrap();
    doc.id
}
