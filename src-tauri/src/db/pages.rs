//! Per-page text of a document. Page numbers start at 1.

use rusqlite::{params, Connection};
use serde::Serialize;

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
    tx.execute("DELETE FROM document_pages WHERE document_id = ?1", params![document_id])?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO document_pages (document_id, page_number, text) VALUES (?1, ?2, ?3)",
        )?;
        for (i, text) in pages.iter().enumerate() {
            stmt.execute(params![document_id, (i + 1) as i32, text])?;
        }
    }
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

/// Pages for a document. Documents saved before pages were stored get them from their
/// stored PDF on first open. If the file is gone the list stays empty and callers fall
/// back to the whole text, without page numbers.
pub fn ensure(conn: &Connection, document_id: &str) -> AppResult<Vec<PageRow>> {
    let existing = list(conn, document_id)?;
    if !existing.is_empty() {
        return Ok(existing);
    }
    let doc = crate::db::documents::get_by_id(conn, document_id)?;
    let path = std::path::PathBuf::from(&doc.stored_path);
    if doc.stored_path.is_empty() || !path.is_file() {
        return Ok(existing);
    }
    let Ok(extracted) = crate::documents::pdf::extract_text(&path) else {
        return Ok(existing);
    };
    replace(conn, document_id, &extracted.pages)?;
    conn.execute(
        "UPDATE documents SET page_count = ?1 WHERE id = ?2",
        params![extracted.page_count, document_id],
    )?;
    list(conn, document_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{documents, Database};

    fn doc(conn: &Connection) -> String {
        documents::insert(
            conn,
            &documents::CreateDocument {
                filename: "a.pdf".into(),
                original_path: "/x/a.pdf".into(),
                stored_path: "/y/a.pdf".into(),
                file_hash: "h".into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap()
        .id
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
    fn a_failed_replace_keeps_the_old_pages() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        replace(&conn, &id, &["keep one".into(), "keep two".into()]).unwrap();
        // A document that does not exist breaks the foreign key on insert.
        assert!(replace(&conn, "missing", &["x".into()]).is_err());
        // And a replace that fails midway leaves this document's pages alone.
        conn.execute_batch("CREATE TRIGGER boom BEFORE INSERT ON document_pages WHEN NEW.text = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        assert!(replace(&conn, &id, &["new one".into(), "boom".into()]).is_err());
        let got = list(&conn, &id).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text, "keep one");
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
    fn ensure_backfills_an_old_document_from_its_stored_pdf() {
        let dir = std::env::temp_dir().join(format!("ldr-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("old.pdf");
        let lines = |p: &str| vec![format!("{p} first"), format!("{p} second")];
        std::fs::write(&pdf_path, crate::testsupport::pdfgen::build_pdf(&[lines("A"), lines("B")])).unwrap();

        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = documents::insert(&conn, &documents::CreateDocument {
            filename: "old.pdf".into(),
            original_path: "/x/old.pdf".into(),
            stored_path: pdf_path.to_string_lossy().to_string(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        }).unwrap().id;
        // An old row: text and a guessed page count, no pages.
        documents::update_text(&conn, &id, "A first A second B first B second", 7).unwrap();
        assert!(list(&conn, &id).unwrap().is_empty());

        let pages = ensure(&conn, &id).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].text, "B first\nB second");
        assert_eq!(documents::get_by_id(&conn, &id).unwrap().page_count, Some(2));
        // Second call reads the table, not the file.
        std::fs::remove_file(&pdf_path).unwrap();
        assert_eq!(ensure(&conn, &id).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_with_a_missing_file_leaves_pages_empty() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn);
        assert!(ensure(&conn, &id).unwrap().is_empty());
    }
}
