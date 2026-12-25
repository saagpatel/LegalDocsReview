use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tauri::{Manager, State};

use super::report_commands::{export_path, reports_dir};
use crate::db::{empty_log, Database};
use crate::db::documents::{self, CreateDocument, Document, DocumentStats};
use crate::db::{pages, reports};
use crate::documents::{compute_file_hash, get_file_size};
use crate::documents::pdf;
use crate::error::AppResult;

fn docs_dir(app_handle: &tauri::AppHandle) -> PathBuf {
    app_handle.path().app_data_dir().expect("failed to get app data dir").join("documents")
}

/// Copies a file under a name of its own first, so that a copy that fails never cuts short the
/// stored file that another document already uses.
fn copy_aside(source: &Path, docs_dir: &Path) -> AppResult<PathBuf> {
    let aside = docs_dir.join(format!("{}.part", uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::copy(source, &aside) {
        let _ = std::fs::remove_file(&aside);
        return Err(e.into());
    }
    Ok(aside)
}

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
    let docs_dir = docs_dir(&app_handle);
    std::fs::create_dir_all(&docs_dir)?;

    let stored_name = format!("{}_{}", &file_hash[..8], filename);
    let stored_path = docs_dir.join(&stored_name);
    let aside = copy_aside(&source, &docs_dir)?;

    // Locked before the file gets its name, so that a delete never sees it without its document.
    let conn = db.conn.lock().expect("db lock poisoned");
    if let Err(e) = std::fs::rename(&aside, &stored_path) {
        let _ = std::fs::remove_file(&aside);
        return Err(e.into());
    }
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
    app_handle: tauri::AppHandle,
) -> AppResult<()> {
    let conn = db.conn.lock().expect("db lock poisoned");
    delete_with_files(&conn, &document_id, &docs_dir(&app_handle), &reports_dir(&app_handle))
}

/// Deletes a document, everything read from it and its files. The rows only go for good once the files
/// are gone, so a document whose file cannot be removed stays in the list and can be deleted again.
fn delete_with_files(conn: &Connection, id: &str, docs_dir: &Path, reports_dir: &Path) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    let stored = PathBuf::from(documents::get_by_id(&tx, id)?.stored_path);
    let report_files: Vec<PathBuf> =
        reports::list_by_document(&tx, id)?.iter().map(|r| export_path(reports_dir, &r.id)).collect();
    let remove_stored = !is_used_by_another(&tx, id, &stored)? && lies_in(&stored, docs_dir)?;
    documents::delete(&tx, id)?;
    if remove_stored {
        remove_if_there(&stored).map_err(|e| kept(format!("its stored file could not be removed: {e}")))?;
    }
    for file in &report_files {
        remove_if_there(file).map_err(|e| {
            std::io::Error::other(format!(
                "A report file could not be removed: {e}. The document stays in the list, so that you can delete it again."
            ))
        })?;
    }
    tx.commit()?;
    empty_log(conn);
    Ok(())
}

fn kept(why: String) -> std::io::Error {
    std::io::Error::other(format!("The document was kept, because {why}"))
}

/// Only a file that is not there counts as removed already. One that cannot be looked at does not.
fn remove_if_there(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// True when the stored file lies in the app's folder, and false when its folder is gone (a database
/// brought over from another Mac). A file anywhere else is not the app's to remove.
fn lies_in(stored: &Path, docs_dir: &Path) -> AppResult<bool> {
    match std::fs::canonicalize(stored.parent().unwrap_or(stored)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(kept(format!("its stored file could not be found: {e}")).into()),
        Ok(folder) if std::fs::canonicalize(docs_dir).is_ok_and(|own| own == folder) => Ok(true),
        Ok(_) => Err(kept("its stored file is not in the app's folder".to_string()).into()),
    }
}

/// Uploading a file twice makes two documents with one stored copy between them. The disk decides
/// what is one file, because on a Mac `Lease.pdf` and `lease.pdf` are.
fn is_used_by_another(conn: &Connection, id: &str, stored: &Path) -> AppResult<bool> {
    let real = std::fs::canonicalize(stored).ok();
    Ok(documents::other_stored_paths(conn, id)?.iter().map(Path::new).any(|other| {
        other == stored || (real.is_some() && std::fs::canonicalize(other).ok() == real)
    }))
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

    fn store(conn: &Connection, folder: &Path, name: &str) -> Document {
        let stored = folder.join(name);
        std::fs::write(&stored, "a contract").unwrap();
        documents::insert(conn, &CreateDocument {
            filename: name.into(),
            original_path: format!("/elsewhere/{name}"),
            stored_path: stored.to_string_lossy().to_string(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        })
        .unwrap()
    }

    /// Gives a document pages, a clause reading, a risk result and a report with its file.
    fn fill(conn: &Connection, folder: &Path, id: &str) -> PathBuf {
        pages::store_extraction(conn, id, "one two", Some(2), &["one".into(), "two".into()]).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO extractions (id, document_id, ai_provider, contract_type, extracted_data)
                 VALUES ('e-{id}', '{id}', 'ollama', 'lease', '{{}}');
             INSERT INTO risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, ai_provider)
                 VALUES ('r-{id}', '{id}', 'e-{id}', 1, 'low', '[]', 'ollama');
             INSERT INTO page_backfill_failed (document_id) VALUES ('{id}');"
        ))
        .unwrap();
        let report = reports::insert(conn, id, "full_analysis", "text", "text").unwrap();
        let file = export_path(folder, &report.id);
        std::fs::write(&file, "text").unwrap();
        file
    }

    fn compare(conn: &Connection, a: &str, b: &str) {
        conn.execute(
            "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences)
             VALUES (?1, ?2, ?3, 'document', '[]')",
            [format!("{a}-{b}").as_str(), a, b],
        )
        .unwrap();
    }

    /// How many rows of each table with a document in it name this document.
    fn rows_of(conn: &Connection, id: &str) -> Vec<(String, i64)> {
        let mut stmt = conn
            .prepare(
                "SELECT m.name, f.\"from\" FROM sqlite_master m, pragma_foreign_key_list(m.name) f
                 WHERE m.type = 'table' AND f.\"table\" = 'documents' ORDER BY 1, 2",
            )
            .unwrap();
        let columns: Vec<(String, String)> =
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|c| c.unwrap()).collect();
        columns
            .iter()
            .map(|(table, column)| {
                let sql = format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1");
                (format!("{table}.{column}"), conn.query_row(&sql, [id], |r| r.get(0)).unwrap())
            })
            .collect()
    }

    #[test]
    fn deleting_a_document_takes_all_that_belongs_to_it_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        // Opened as the app opens it, because foreign keys only act when they are switched on.
        let db = Database::new(&dir.path().join("test.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let [gone, kept, third] = ["gone.pdf", "kept.pdf", "third.pdf"].map(|n| store(&conn, dir.path(), n));
        let gone_report = fill(&conn, dir.path(), &gone.id);
        let kept_report = fill(&conn, dir.path(), &kept.id);
        compare(&conn, &gone.id, &kept.id);
        compare(&conn, &kept.id, &gone.id);
        compare(&conn, &kept.id, &third.id);
        let before = rows_of(&conn, &gone.id);
        assert_eq!(before.len(), 7, "a new table with a document in it: fill it in this test");
        assert!(before.iter().all(|(_, n)| *n > 0), "{before:?}");

        delete_with_files(&conn, &gone.id, dir.path(), dir.path()).unwrap();

        assert!(!Path::new(&gone.stored_path).exists() && !gone_report.exists());
        assert!(Path::new(&kept.stored_path).exists() && kept_report.exists());
        assert!(documents::get_by_id(&conn, &gone.id).is_err());
        let after = rows_of(&conn, &gone.id);
        assert!(after.iter().all(|(_, n)| *n == 0), "{after:?}");
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM comparisons"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM document_pages"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM reports"), 1);
    }

    #[test]
    fn a_stored_copy_stays_until_its_last_document_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let first = store(&conn, dir.path(), "same.pdf");
        let second = store(&conn, dir.path(), "same.pdf");
        delete_with_files(&conn, &first.id, dir.path(), dir.path()).unwrap();
        assert!(Path::new(&second.stored_path).exists());
        delete_with_files(&conn, &second.id, dir.path(), dir.path()).unwrap();
        assert!(!Path::new(&second.stored_path).exists());
    }

    #[test]
    fn a_stored_copy_stays_when_another_document_names_it_by_another_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let first = store(&conn, dir.path(), "same.pdf");
        let second = store(&conn, dir.path(), "sub/../same.pdf");
        assert_ne!(first.stored_path, second.stored_path);
        delete_with_files(&conn, &first.id, dir.path(), dir.path()).unwrap();
        assert!(Path::new(&second.stored_path).exists());
    }

    #[test]
    fn a_document_stays_when_its_file_cannot_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let report = fill(&conn, dir.path(), &doc.id);
        // A folder in place of the file: removing it as a file fails.
        std::fs::remove_file(&doc.stored_path).unwrap();
        std::fs::create_dir(&doc.stored_path).unwrap();
        let err = delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap_err();
        assert!(err.to_string().contains("The document was kept"), "{err}");
        assert!(documents::get_by_id(&conn, &doc.id).is_ok() && report.exists());
        assert_eq!(pages::list(&conn, &doc.id).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_document_stays_when_its_folder_cannot_be_searched() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("documents");
        std::fs::create_dir(&docs).unwrap();
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, &docs, "a.pdf");
        let allow = |mode| std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(mode)).unwrap();
        allow(0o000);
        // Root may look anywhere, so there is nothing to test then.
        let closed = std::fs::metadata(&doc.stored_path).is_err();
        let answer = delete_with_files(&conn, &doc.id, &docs, dir.path());
        allow(0o700);
        if closed {
            assert!(answer.is_err());
            assert!(documents::get_by_id(&conn, &doc.id).is_ok() && Path::new(&doc.stored_path).exists());
        }
    }

    #[test]
    fn a_file_outside_the_folder_of_the_app_is_never_removed() {
        let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, elsewhere.path(), "a.pdf");
        let err = delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap_err();
        assert!(err.to_string().contains("not in the app's folder"), "{err}");
        assert!(documents::get_by_id(&conn, &doc.id).is_ok() && Path::new(&doc.stored_path).exists());
        // The folder is gone as a whole: there is nothing to remove, and the document can go.
        elsewhere.close().unwrap();
        delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap();
        assert!(documents::get_by_id(&conn, &doc.id).is_err());
    }

    #[test]
    fn deleted_text_is_not_left_in_the_database_file_or_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let secret = "a made-up secret clause ".repeat(500);
        pages::store_extraction(&conn, &doc.id, &secret, Some(1), std::slice::from_ref(&secret)).unwrap();
        let on_disk = || {
            let read = |end: &str| std::fs::read(dir.path().join(format!("test.db{end}"))).unwrap_or_default();
            [read(""), read("-wal")].iter().any(|f| f.windows(14).any(|w| w == b"made-up secret"))
        };
        assert!(on_disk());
        delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap();
        assert!(!on_disk());
    }

    #[test]
    fn a_copy_that_fails_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        assert!(copy_aside(&dir.path().join("missing.pdf"), dir.path()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
