//! Per-page text of a document. Page numbers start at 1. A scanned page inside a PDF is stored
//! as an empty string, so page numbers still line up with the PDF.

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::db::Database;
use crate::error::AppResult;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PageRow {
    pub page_number: i32,
    pub text: String,
}

fn write_pages(tx: &rusqlite::Transaction<'_>, document_id: &str, pages: &[String]) -> AppResult<()> {
    tx.execute("DELETE FROM document_pages WHERE document_id = ?1", params![document_id])?;
    let mut stmt = tx.prepare(
        "INSERT INTO document_pages (document_id, page_number, text) VALUES (?1, ?2, ?3)",
    )?;
    for (i, text) in pages.iter().enumerate() {
        stmt.execute(params![document_id, (i + 1) as i32, text])?;
    }
    Ok(())
}

/// Store the result of reading a PDF: the joined text, the real page count, the status and every
/// page, in one transaction. A failure leaves the document exactly as it was, so three pages of
/// forty can never stand for a whole document.
pub fn store_extraction(
    conn: &Connection,
    document_id: &str,
    text: &str,
    page_count: Option<i32>,
    pages: &[String],
) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    let rows = tx.execute(
        "UPDATE documents SET raw_text = ?1, page_count = ?2, processing_status = 'extracted',
                error_message = NULL, updated_at = datetime('now')
         WHERE id = ?3",
        params![text, page_count, document_id],
    )?;
    if rows == 0 {
        return Err(crate::error::AppError::NotFound(format!("Document {document_id} not found")));
    }
    write_pages(&tx, document_id, pages)?;
    tx.execute("DELETE FROM page_backfill_failed WHERE document_id = ?1", params![document_id])?;
    tx.commit()?;
    Ok(())
}

pub fn list(conn: &Connection, document_id: &str) -> AppResult<Vec<PageRow>> {
    let mut stmt = conn.prepare(
        "SELECT page_number, text FROM document_pages WHERE document_id = ?1 ORDER BY page_number",
    )?;
    let rows = stmt
        .query_map(params![document_id], |r| {
            Ok(PageRow { page_number: r.get(0)?, text: r.get(1)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Why a document has no stored pages after [`ensure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoPages {
    /// The row never finished extraction (`pending`) and needs a new extraction, not a backfill.
    Pending,
    /// There is no stored file to read.
    FileGone,
    /// The stored file is not the file that was uploaded (its hash differs), or could not be hashed.
    FileChanged,
    /// The PDF library could not read the file, now or on an earlier try with this library version.
    Unreadable,
    /// The file could not be read for a reason that may pass (a busy disk, no thread to run on).
    /// It is tried again next time.
    TryAgain,
}

#[derive(Serialize)]
pub struct PageSet {
    pub pages: Vec<PageRow>,
    pub missing: Option<NoPages>,
}

fn none(reason: NoPages) -> AppResult<PageSet> {
    Ok(PageSet { pages: Vec::new(), missing: Some(reason) })
}

/// Pages for a document. A document saved by an older build has none, so they are read from its
/// stored PDF the first time it is opened. That happens only when the document already has text, the
/// stored file is still there and is the uploaded file (same hash), and an earlier try with this PDF
/// library did not already fail. When there are no pages, the answer says why.
///
/// The database lock is not held while the PDF is read, and the read runs on a blocking thread. A
/// panic inside the PDF library ends that read with an error; it does not cover a file that makes
/// the library recurse until the process aborts, or one that never finishes.
pub async fn ensure(db: &Database, document_id: &str) -> AppResult<PageSet> {
    ensure_with(db, document_id, crate::documents::pdf::read_blocking).await
}

pub(crate) async fn ensure_with<F, Fut>(db: &Database, document_id: &str, read: F) -> AppResult<PageSet>
where
    F: FnOnce(std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = AppResult<crate::documents::pdf::PdfExtractionResult>>,
{
    let (doc, failed_with) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let existing = list(&conn, document_id)?;
        if !existing.is_empty() {
            return Ok(PageSet { pages: existing, missing: None });
        }
        let doc = crate::db::documents::get_by_id(&conn, document_id)?;
        let failed_with: Option<String> = conn
            .query_row(
                "SELECT reader_version FROM page_backfill_failed WHERE document_id = ?1",
                params![document_id],
                |r| r.get(0),
            )
            .ok();
        (doc, failed_with)
    };
    if doc.raw_text.is_none() {
        return none(NoPages::Pending);
    }
    if failed_with.as_deref() == Some(crate::documents::pdf::READER_VERSION) {
        return none(NoPages::Unreadable);
    }
    let path = std::path::PathBuf::from(&doc.stored_path);
    if doc.stored_path.is_empty() || !path.is_file() {
        return none(NoPages::FileGone);
    }
    // Only the file that was uploaded may fill in its pages.
    match crate::documents::compute_file_hash(&path) {
        Ok(h) if h == doc.file_hash => {}
        _ => return none(NoPages::FileChanged),
    }

    let result = read(path).await;

    let conn = db.conn.lock().expect("db lock poisoned");
    match result {
        // Another file has taken its place since the look above.
        Ok(extracted) if extracted.file_hash != doc.file_hash => none(NoPages::FileChanged),
        // The text was read but the page numbers cannot be trusted: store no pages, and do not try again.
        Ok(extracted) if extracted.pages.is_empty() => {
            conn.execute(
                "INSERT OR REPLACE INTO page_backfill_failed (document_id, reader_version) VALUES (?1, ?2)",
                params![document_id, crate::documents::pdf::READER_VERSION],
            )?;
            none(NoPages::Unreadable)
        }
        Ok(extracted) => {
            let tx = conn.unchecked_transaction()?;
            write_pages(&tx, document_id, &extracted.pages)?;
            tx.execute(
                "UPDATE documents SET page_count = ?1 WHERE id = ?2",
                params![extracted.page_count, document_id],
            )?;
            tx.execute("DELETE FROM page_backfill_failed WHERE document_id = ?1", params![document_id])?;
            tx.commit()?;
            Ok(PageSet { pages: list(&conn, document_id)?, missing: None })
        }
        // The PDF library could not read this file: remember that for this library version.
        Err(crate::error::AppError::PdfExtraction(_)) => {
            log::warn!("pages: document {document_id}: the PDF library could not read the stored file");
            conn.execute(
                "INSERT OR REPLACE INTO page_backfill_failed (document_id, reader_version) VALUES (?1, ?2)",
                params![document_id, crate::documents::pdf::READER_VERSION],
            )?;
            none(NoPages::Unreadable)
        }
        // Anything else may pass, so it is not remembered.
        Err(e) => {
            log::warn!("pages: document {document_id}: read failed ({}), will try again", error_kind(&e));
            none(NoPages::TryAgain)
        }
    }
}

pub(crate) fn error_kind(e: &crate::error::AppError) -> &'static str {
    use crate::error::AppError::*;
    match e {
        Database(_) => "database",
        Io(_) => "file",
        PdfExtraction(_) => "pdf",
        AiProvider(_) => "provider",
        Stopped(_) => "stopped",
        Json(_) => "json",
        Http(_) => "http",
        Validation(_) => "validation",
        NotFound(_) => "not found",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::documents;
    use crate::documents::pdf::PdfExtractionResult;
    use crate::error::AppError;
    use crate::testsupport::pdfgen::build_pdf;

    fn run<T>(f: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(f)
    }

    fn doc_with(conn: &Connection, path: &str, hash: &str) -> String {
        documents::insert(
            conn,
            &documents::CreateDocument {
                filename: "a.pdf".into(),
                original_path: "/x/a.pdf".into(),
                stored_path: path.into(),
                file_hash: hash.into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap()
        .id
    }

    fn doc(conn: &Connection) -> String {
        doc_with(conn, "/y/a.pdf", "h")
    }

    fn lines(p: &str) -> Vec<String> {
        vec![format!("{p} first"), format!("{p} second")]
    }

    /// A PDF on disk and a document row that points at it with the file's real hash, as an upload
    /// would have written it. `with_text` is false for an old row that never finished.
    fn old_document(db: &Database, dir: &std::path::Path, pages: &[Vec<String>], with_text: bool) -> String {
        let path = dir.join("old.pdf");
        std::fs::write(&path, build_pdf(pages)).unwrap();
        let hash = crate::documents::compute_file_hash(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc_with(&conn, &path.to_string_lossy(), &hash);
        if with_text {
            documents::update_text(&conn, &id, "old joined text", 7).unwrap();
        }
        id
    }

    fn store(conn: &Connection, id: &str, pages: &[&str]) {
        let owned: Vec<String> = pages.iter().map(|s| s.to_string()).collect();
        store_extraction(conn, id, "text", Some(owned.len() as i32), &owned).unwrap();
    }

    fn marker(db: &Database, id: &str) -> Option<String> {
        db.conn
            .lock()
            .unwrap()
            .query_row("SELECT reader_version FROM page_backfill_failed WHERE document_id = ?1", [id], |r| r.get(0))
            .ok()
    }

    #[test]
    fn pages_round_trip_in_order_and_are_replaced_by_a_new_store() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        store(&conn, &id, &["one", "two", "three"]);
        let got = list(&conn, &id).unwrap();
        assert_eq!(got.iter().map(|p| p.page_number).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(got[1].text, "two");
        store(&conn, &id, &["only"]);
        assert_eq!(list(&conn, &id).unwrap().len(), 1);
    }

    #[test]
    fn pages_go_with_their_document() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        store(&conn, &id, &["one"]);
        documents::delete(&conn, &id).unwrap();
        assert!(list(&conn, &id).unwrap().is_empty());
    }

    #[test]
    fn a_failed_store_leaves_text_page_count_and_pages_as_they_were() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        store_extraction(&conn, &id, "old text", Some(2), &["a".into(), "b".into()]).unwrap();
        conn.execute_batch("CREATE TRIGGER boom BEFORE INSERT ON document_pages WHEN NEW.text = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        assert!(store_extraction(&conn, &id, "new text", Some(40), &["x".into(), "boom".into()]).is_err());
        let d = documents::get_by_id(&conn, &id).unwrap();
        assert_eq!(d.raw_text.as_deref(), Some("old text"));
        assert_eq!(d.page_count, Some(2));
        assert_eq!(list(&conn, &id).unwrap().len(), 2);
        // A document that does not exist is an error and writes nothing.
        assert!(store_extraction(&conn, "missing", "t", Some(1), &["x".into()]).is_err());
    }

    #[test]
    fn ensure_backfills_an_old_document_from_its_stored_pdf_and_fixes_the_page_count() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A"), lines("B")], true);
        assert!(list(&db.conn.lock().unwrap(), &id).unwrap().is_empty());

        let set = run(ensure(&db, &id)).unwrap();
        assert_eq!(set.missing, None);
        assert_eq!(set.pages.len(), 2);
        assert_eq!(set.pages[1].text, "B first\nB second");
        assert_eq!(documents::get_by_id(&db.conn.lock().unwrap(), &id).unwrap().page_count, Some(2));
        // The second call reads the table, not the file.
        std::fs::remove_file(dir.path().join("old.pdf")).unwrap();
        assert_eq!(run(ensure(&db, &id)).unwrap().pages.len(), 2);
    }

    #[test]
    fn each_reason_for_no_pages_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        // Pending: no text yet.
        let pending = old_document(&db, dir.path(), &[lines("A")], false);
        assert_eq!(run(ensure(&db, &pending)).unwrap().missing, Some(NoPages::Pending));
        // File gone.
        let gone = {
            let conn = db.conn.lock().unwrap();
            let id = doc(&conn);
            documents::update_text(&conn, &id, "text", 1).unwrap();
            id
        };
        assert_eq!(run(ensure(&db, &gone)).unwrap().missing, Some(NoPages::FileGone));
        // File changed.
        let changed = old_document(&db, dir.path(), &[lines("A")], true);
        std::fs::write(dir.path().join("old.pdf"), build_pdf(&[lines("Different")])).unwrap();
        assert_eq!(run(ensure(&db, &changed)).unwrap().missing, Some(NoPages::FileChanged));
        assert!(list(&db.conn.lock().unwrap(), &changed).unwrap().is_empty());
    }

    #[test]
    fn a_pending_row_is_left_pending() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A")], false);
        run(ensure(&db, &id)).unwrap();
        assert_eq!(documents::get_by_id(&db.conn.lock().unwrap(), &id).unwrap().processing_status, "pending");
    }

    #[test]
    fn a_scan_is_tried_once_per_library_version_not_on_every_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        // A PDF with pages but no text: the parser reports it, so it is remembered with this version.
        let id = old_document(&db, dir.path(), &[vec![], vec![]], true);
        assert_eq!(run(ensure(&db, &id)).unwrap().missing, Some(NoPages::Unreadable));
        assert_eq!(marker(&db, &id).as_deref(), Some(crate::documents::pdf::READER_VERSION));
        // Even if the file were now readable, the same library does not look again.
        let path = dir.path().join("old.pdf");
        std::fs::write(&path, build_pdf(&[lines("A")])).unwrap();
        let hash = crate::documents::compute_file_hash(&path).unwrap();
        db.conn.lock().unwrap().execute("UPDATE documents SET file_hash = ?1 WHERE id = ?2", params![hash, id]).unwrap();
        assert_eq!(run(ensure(&db, &id)).unwrap().missing, Some(NoPages::Unreadable));
        // A mark made by another library version is not trusted: the file is read again.
        db.conn.lock().unwrap().execute("UPDATE page_backfill_failed SET reader_version = 'pdf-extract 0.0.1'", []).unwrap();
        let set = run(ensure(&db, &id)).unwrap();
        assert_eq!(set.pages.len(), 1);
        assert_eq!(marker(&db, &id), None, "a successful read clears the mark");
    }

    #[test]
    fn a_file_that_changes_right_before_it_is_read_gives_no_pages() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A")], true);
        let own = std::fs::read(dir.path().join("old.pdf")).unwrap();
        for no_page_numbers in [false, true] {
            let set = run(ensure_with(&db, &id, |path| async move {
                std::fs::write(&path, build_pdf(&[lines("B"), lines("C")])).unwrap();
                let mut read = crate::documents::pdf::extract_text(&path)?;
                if no_page_numbers {
                    read.pages.clear();
                }
                Ok(read)
            }))
            .unwrap();
            assert_eq!((set.pages.len(), set.missing), (0, Some(NoPages::FileChanged)));
            assert_eq!(marker(&db, &id), None);
            std::fs::write(dir.path().join("old.pdf"), &own).unwrap();
        }
        assert_eq!(run(ensure(&db, &id)).unwrap().pages.len(), 1);
    }

    #[test]
    fn a_failure_that_may_pass_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A")], true);
        let set = run(ensure_with(&db, &id, |_| async {
            Err::<PdfExtractionResult, _>(AppError::Io(std::io::Error::other("busy")))
        }))
        .unwrap();
        assert_eq!(set.missing, Some(NoPages::TryAgain));
        assert_eq!(marker(&db, &id), None);
        // Next time it works.
        assert_eq!(run(ensure(&db, &id)).unwrap().pages.len(), 1);
    }

    #[test]
    fn a_pdf_that_crashes_the_reader_is_remembered_and_the_lock_still_works() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let path = dir.path().join("old.pdf");
        let mut pdf = build_pdf(&[lines("A")]);
        let at = pdf.windows(15).position(|w| w == b"WinAnsiEncoding").unwrap();
        pdf[at..at + 15].copy_from_slice(b"FooBarBazEncodi");
        std::fs::write(&path, &pdf).unwrap();
        let hash = crate::documents::compute_file_hash(&path).unwrap();
        let id = {
            let conn = db.conn.lock().unwrap();
            let id = doc_with(&conn, &path.to_string_lossy(), &hash);
            documents::update_text(&conn, &id, "text", 1).unwrap();
            id
        };
        assert_eq!(run(ensure(&db, &id)).unwrap().missing, Some(NoPages::Unreadable));
        assert!(marker(&db, &id).is_some());
        assert!(documents::get_by_id(&db.conn.lock().unwrap(), &id).is_ok());
    }

    #[test]
    fn the_database_lock_is_free_while_a_pdf_is_being_read() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A")], true);
        let set = run(ensure_with(&db, &id, |path| {
            let free = db.conn.try_lock().is_ok();
            async move {
                assert!(free, "the lock was held while the PDF was being read");
                crate::documents::pdf::extract_text(&path)
            }
        }))
        .unwrap();
        assert_eq!(set.pages.len(), 1);
    }

    #[test]
    fn a_pdf_whose_page_numbers_cannot_be_trusted_gets_no_pages_and_is_not_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let path = dir.path().join("old.pdf");
        let mut pdf = build_pdf(&[lines("A"), lines("B"), lines("C")]);
        let marker_text = b"/Type /Page /Parent";
        let first = pdf.windows(marker_text.len()).position(|w| w == marker_text).unwrap();
        let second = first + 1 + pdf[first + 1..].windows(marker_text.len()).position(|w| w == marker_text).unwrap();
        pdf[second..second + 5].copy_from_slice(b"/Tyxe");
        std::fs::write(&path, &pdf).unwrap();
        let hash = crate::documents::compute_file_hash(&path).unwrap();
        let id = {
            let conn = db.conn.lock().unwrap();
            let id = doc_with(&conn, &path.to_string_lossy(), &hash);
            documents::update_text(&conn, &id, "text", 3).unwrap();
            id
        };
        let set = run(ensure(&db, &id)).unwrap();
        assert!(set.pages.is_empty());
        assert_eq!(set.missing, Some(NoPages::Unreadable));
        assert!(marker(&db, &id).is_some());
    }
}
