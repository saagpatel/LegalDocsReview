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

/// Replace every stored page of a document, all or nothing: if any page fails to save, the old
/// pages stay.
pub fn replace(conn: &Connection, document_id: &str, pages: &[String]) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    write_pages(&tx, document_id, pages)?;
    tx.commit()?;
    Ok(())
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
    page_count: i32,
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

/// Pages for a document. A document saved by an older build has none, so they are read from its
/// stored PDF the first time it is opened. That happens only when:
/// - the document has text already (a row that never finished extraction, `pending`, still needs
///   a new extraction and is left alone),
/// - the stored file is still there and is the file that was uploaded (its hash matches), and
/// - an earlier try did not already fail (a scan with no text is not read again on every open).
///
/// The database lock is not held while the PDF is read, and the reader runs on a thread of its
/// own, so a PDF that crashes the PDF library cannot poison the lock or stop the app.
pub fn ensure(db: &Database, document_id: &str) -> AppResult<Vec<PageRow>> {
    let (doc, failed_before) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let existing = list(&conn, document_id)?;
        if !existing.is_empty() {
            return Ok(existing);
        }
        let doc = crate::db::documents::get_by_id(&conn, document_id)?;
        let failed: i64 = conn.query_row(
            "SELECT COUNT(*) FROM page_backfill_failed WHERE document_id = ?1",
            params![document_id],
            |r| r.get(0),
        )?;
        (doc, failed > 0)
    };
    if doc.raw_text.is_none() || failed_before || doc.stored_path.is_empty() {
        return Ok(Vec::new());
    }
    let path = std::path::PathBuf::from(&doc.stored_path);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    // Only the file that was uploaded may fill in its pages.
    match crate::documents::compute_file_hash(&path) {
        Ok(h) if h == doc.file_hash => {}
        _ => return Ok(Vec::new()),
    }

    let result = crate::documents::pdf::extract_text_guarded(&path);

    let conn = db.conn.lock().expect("db lock poisoned");
    match result {
        Ok(extracted) => {
            let tx = conn.unchecked_transaction()?;
            write_pages(&tx, document_id, &extracted.pages)?;
            tx.execute(
                "UPDATE documents SET page_count = ?1 WHERE id = ?2",
                params![extracted.page_count, document_id],
            )?;
            tx.commit()?;
            list(&conn, document_id)
        }
        Err(e) => {
            log::warn!("Could not read the pages of document {document_id}: {e}");
            conn.execute(
                "INSERT OR IGNORE INTO page_backfill_failed (document_id) VALUES (?1)",
                params![document_id],
            )?;
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::documents;
    use crate::testsupport::pdfgen::build_pdf;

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

    /// A PDF on disk and a document row that points at it with the file's real hash, as an
    /// upload would have written it. `with_text` is false for an old row that never finished.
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

    fn lines(p: &str) -> Vec<String> {
        vec![format!("{p} first"), format!("{p} second")]
    }

    #[test]
    fn pages_round_trip_in_order_and_replace() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        replace(&conn, &id, &["one".into(), "two".into(), "three".into()]).unwrap();
        let got = list(&conn, &id).unwrap();
        assert_eq!(got.iter().map(|p| p.page_number).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(got[1].text, "two");
        replace(&conn, &id, &["only".into()]).unwrap();
        assert_eq!(list(&conn, &id).unwrap().len(), 1);
    }

    #[test]
    fn pages_go_with_their_document() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        replace(&conn, &id, &["one".into()]).unwrap();
        documents::delete(&conn, &id).unwrap();
        assert!(list(&conn, &id).unwrap().is_empty());
    }

    #[test]
    fn a_failed_replace_keeps_the_old_pages() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        replace(&conn, &id, &["keep one".into(), "keep two".into()]).unwrap();
        assert!(replace(&conn, "missing", &["x".into()]).is_err());
        conn.execute_batch("CREATE TRIGGER boom BEFORE INSERT ON document_pages WHEN NEW.text = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        assert!(replace(&conn, &id, &["new one".into(), "boom".into()]).is_err());
        let got = list(&conn, &id).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text, "keep one");
    }

    #[test]
    fn a_failed_store_leaves_text_page_count_and_pages_as_they_were() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        store_extraction(&conn, &id, "old text", 2, &["a".into(), "b".into()]).unwrap();
        conn.execute_batch("CREATE TRIGGER boom BEFORE INSERT ON document_pages WHEN NEW.text = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        assert!(store_extraction(&conn, &id, "new text", 40, &["x".into(), "boom".into()]).is_err());
        let d = documents::get_by_id(&conn, &id).unwrap();
        assert_eq!(d.raw_text.as_deref(), Some("old text"));
        assert_eq!(d.page_count, Some(2));
        assert_eq!(list(&conn, &id).unwrap().len(), 2);
    }

    #[test]
    fn ensure_backfills_an_old_document_from_its_stored_pdf_and_fixes_the_page_count() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A"), lines("B")], true);
        assert!(list(&db.conn.lock().unwrap(), &id).unwrap().is_empty());

        let pages = ensure(&db, &id).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].text, "B first\nB second");
        let conn = db.conn.lock().unwrap();
        assert_eq!(documents::get_by_id(&conn, &id).unwrap().page_count, Some(2));
        drop(conn);
        // The second call reads the table, not the file.
        std::fs::remove_file(dir.path().join("old.pdf")).unwrap();
        assert_eq!(ensure(&db, &id).unwrap().len(), 2);
    }

    #[test]
    fn ensure_leaves_a_row_that_never_finished_extraction_alone() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        // raw_text is NULL: the row is still pending and needs a new extraction, not pages.
        let id = old_document(&db, dir.path(), &[lines("A")], false);
        assert!(ensure(&db, &id).unwrap().is_empty());
        let conn = db.conn.lock().unwrap();
        assert_eq!(documents::get_by_id(&conn, &id).unwrap().processing_status, "pending");
    }

    #[test]
    fn ensure_does_not_trust_a_file_that_is_not_the_one_uploaded() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, dir.path(), &[lines("A")], true);
        std::fs::write(dir.path().join("old.pdf"), build_pdf(&[lines("Different")])).unwrap();
        assert!(ensure(&db, &id).unwrap().is_empty());
    }

    #[test]
    fn ensure_with_a_missing_file_leaves_pages_empty() {
        let db = Database::in_memory().unwrap();
        let id = {
            let conn = db.conn.lock().unwrap();
            let id = doc(&conn);
            documents::update_text(&conn, &id, "text", 1).unwrap();
            id
        };
        assert!(ensure(&db, &id).unwrap().is_empty());
    }

    #[test]
    fn a_scan_is_tried_once_not_on_every_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::in_memory().unwrap();
        // A PDF with pages but no text.
        let id = old_document(&db, dir.path(), &[vec![], vec![]], true);
        assert!(ensure(&db, &id).unwrap().is_empty());
        let marked: i64 = db
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM page_backfill_failed WHERE document_id = ?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(marked, 1);
        // Even if the file were now readable, a failed try is not repeated.
        let path = dir.path().join("old.pdf");
        std::fs::write(&path, build_pdf(&[lines("A")])).unwrap();
        let new_hash = crate::documents::compute_file_hash(&path).unwrap();
        db.conn.lock().unwrap().execute("UPDATE documents SET file_hash = ?1 WHERE id = ?2", params![new_hash, id]).unwrap();
        assert!(ensure(&db, &id).unwrap().is_empty());
    }

    #[test]
    fn a_pdf_that_crashes_the_reader_does_not_poison_the_lock_or_stop_later_calls() {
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
        assert!(ensure(&db, &id).unwrap().is_empty());
        // The lock still works and the document is still readable.
        assert!(documents::get_by_id(&db.conn.lock().unwrap(), &id).is_ok());
    }
}
