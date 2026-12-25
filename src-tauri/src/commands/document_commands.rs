use std::path::PathBuf;
use tauri::{Manager, State};

use crate::db::Database;
use crate::db::documents::{self, CreateDocument, Document, DocumentStats};
use crate::db::pages;
use crate::documents::{compute_file_hash, get_file_size};
use crate::documents::pdf;
use crate::error::AppResult;

#[tauri::command]
pub async fn upload_document(
    db: State<'_, Database>,
    file_path: String,
    contract_type: String,
    app_handle: tauri::AppHandle,
) -> AppResult<Document> {
    let source = PathBuf::from(&file_path);

    let filename = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown.pdf".to_string());

    let file_hash = compute_file_hash(&source)?;
    let file_size = get_file_size(&source)?;

    // Store document in app data directory
    let app_data = app_handle
        .path()
        .app_data_dir()
        .expect("failed to get app data dir");
    let docs_dir = app_data.join("documents");
    std::fs::create_dir_all(&docs_dir)?;

    let stored_name = format!("{}_{}", &file_hash[..8], filename);
    let stored_path = docs_dir.join(&stored_name);
    std::fs::copy(&source, &stored_path)?;

    let conn = db.conn.lock().expect("db lock poisoned");
    let doc = documents::insert(
        &conn,
        &CreateDocument {
            filename,
            original_path: file_path,
            stored_path: stored_path.to_string_lossy().to_string(),
            file_hash,
            file_size,
            contract_type,
        },
    )?;

    Ok(doc)
}

/// Read a document's PDF and store its text, real page count, status and pages together. The
/// database lock is not held while the PDF is read. A PDF that makes the PDF library panic ends as
/// status "error" with a clear message; the read runs on a blocking thread. (A file that makes the
/// library recurse until the process aborts, or never finishes, is not covered.)
pub async fn extract_text_for(db: &Database, document_id: &str) -> AppResult<Document> {
    let stored_path = {
        let conn = db.conn.lock().expect("db lock poisoned");
        documents::get_by_id(&conn, document_id)?.stored_path
    };

    let result = pdf::read_blocking(PathBuf::from(&stored_path)).await;

    let conn = db.conn.lock().expect("db lock poisoned");
    match result {
        Ok(extraction) => {
            pages::store_extraction(&conn, document_id, &extraction.text, extraction.page_count, &extraction.pages)?;
        }
        Err(e) => {
            documents::update_status(&conn, document_id, "error", Some(&e.to_string()))?;
            return Err(e);
        }
    }

    documents::get_by_id(&conn, document_id)
}

/// Open a document. One saved by an older build gets its pages now, but a failure to fill them in
/// is logged (the kind of error and the document id, never the file path) and never stops the
/// document from opening.
pub async fn open_document(db: &Database, document_id: &str) -> AppResult<Document> {
    if let Err(e) = pages::ensure(db, document_id).await {
        log::warn!("pages: document {document_id}: not stored ({})", pages::error_kind(&e));
    }
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::get_by_id(&conn, document_id)
}

/// The stored pages, and when there are none, why (so the screen can say so instead of showing nothing).
pub async fn document_pages(db: &Database, document_id: &str) -> AppResult<pages::PageSet> {
    pages::ensure(db, document_id).await
}

#[tauri::command]
pub async fn extract_document_text(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Document> {
    extract_text_for(&db, &document_id).await
}

#[tauri::command]
pub async fn get_document(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Document> {
    open_document(&db, &document_id).await
}

#[tauri::command]
pub async fn get_document_pages(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<pages::PageSet> {
    document_pages(&db, &document_id).await
}

#[tauri::command]
pub async fn list_documents(db: State<'_, Database>) -> AppResult<Vec<Document>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::list_all(&conn)
}

#[tauri::command]
pub async fn delete_document(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<()> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let doc = documents::get_by_id(&conn, &document_id)?;

    // Remove stored file
    let stored = PathBuf::from(&doc.stored_path);
    if stored.exists() {
        std::fs::remove_file(&stored)?;
    }

    documents::delete(&conn, &document_id)
}

#[tauri::command]
pub async fn get_document_stats(db: State<'_, Database>) -> AppResult<DocumentStats> {
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::get_stats(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::pdfgen::{build_pdf, build_pdf_compact};

    fn lines(p: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{p} line {i}")).collect()
    }

    fn add_document(db: &Database, path: &std::path::Path) -> String {
        let hash = compute_file_hash(path).unwrap();
        let conn = db.conn.lock().unwrap();
        documents::insert(&conn, &CreateDocument {
            filename: "a.pdf".into(),
            original_path: "/x/a.pdf".into(),
            stored_path: path.to_string_lossy().to_string(),
            file_hash: hash,
            file_size: 1,
            contract_type: "lease".into(),
        })
        .unwrap()
        .id
    }

    #[test]
    fn extracting_stores_the_text_the_real_page_count_and_every_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        // Written as /Type/Page with no space: counting that string by hand finds nothing.
        std::fs::write(&path, build_pdf_compact(&[lines("A", 2), lines("B", 2), lines("C", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);

        let doc = tauri::async_runtime::block_on(extract_text_for(&db, &id)).unwrap();

        assert_eq!(doc.processing_status, "extracted");
        assert_eq!(doc.page_count, Some(3));
        assert!(doc.raw_text.unwrap().contains("B line 1"));
        let stored = pages::list(&db.conn.lock().unwrap(), &id).unwrap();
        assert_eq!(stored.len(), 3);
        assert_eq!(stored[2].text, "C line 0\nC line 1");
    }

    #[test]
    fn a_pdf_that_crashes_the_reader_ends_as_an_error_status_and_the_app_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.pdf");
        let mut pdf = build_pdf(&[lines("A", 2)]);
        let at = pdf.windows(15).position(|w| w == b"WinAnsiEncoding").unwrap();
        pdf[at..at + 15].copy_from_slice(b"FooBarBazEncodi");
        std::fs::write(&path, &pdf).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);

        let err = tauri::async_runtime::block_on(extract_text_for(&db, &id)).unwrap_err();
        assert!(err.to_string().contains("crashed"), "{err}");

        let doc = documents::get_by_id(&db.conn.lock().unwrap(), &id).unwrap();
        assert_eq!(doc.processing_status, "error");
        assert!(doc.error_message.unwrap().contains("crashed"));
        assert!(doc.raw_text.is_none());
    }

    #[test]
    fn opening_an_old_document_fills_in_its_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2), lines("B", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        {
            let conn = db.conn.lock().unwrap();
            documents::update_text(&conn, &id, "old text", 9).unwrap();
        }
        let doc = tauri::async_runtime::block_on(open_document(&db, &id)).unwrap();
        assert_eq!(doc.page_count, Some(2));
        assert_eq!(tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap().missing, None);
        assert_eq!(tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap().pages.len(), 2);
    }

    #[test]
    fn opening_a_document_still_works_when_only_the_page_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        {
            let conn = db.conn.lock().unwrap();
            documents::update_text(&conn, &id, "old text", 1).unwrap();
            conn.execute_batch("CREATE TRIGGER no_pages BEFORE INSERT ON document_pages BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
        }
        let doc = tauri::async_runtime::block_on(open_document(&db, &id)).expect("the document still opens");
        assert_eq!(doc.id, id);
        assert!(tauri::async_runtime::block_on(document_pages(&db, &id)).is_err(), "asking for the pages directly still reports the failure");
    }

    #[test]
    fn the_pages_command_says_why_when_there_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        // No text yet: pending, not "no pages" without a word.
        let set = tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap();
        assert!(set.pages.is_empty());
        assert_eq!(set.missing, Some(pages::NoPages::Pending));
        assert_eq!(serde_json::to_value(&set).unwrap()["missing"], "pending");
    }
}
