use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub filename: String,
    pub original_path: String,
    pub stored_path: String,
    pub file_hash: String,
    pub file_size: i64,
    pub contract_type: String,
    pub raw_text: Option<String>,
    pub page_count: Option<i32>,
    pub processing_status: String,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub is_baseline: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateDocument {
    pub filename: String,
    pub original_path: String,
    pub stored_path: String,
    pub file_hash: String,
    pub file_size: i64,
    pub contract_type: String,
}

#[cfg(test)]
pub fn insert(conn: &Connection, doc: &CreateDocument) -> AppResult<Document> {
    insert_as(conn, &uuid::Uuid::new_v4().to_string(), doc)
}

/// The caller chooses the id, because the stored file is named after it.
pub fn insert_as(conn: &Connection, id: &str, doc: &CreateDocument) -> AppResult<Document> {
    conn.execute(
        "INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, doc.filename, doc.original_path, doc.stored_path, doc.file_hash, doc.file_size, doc.contract_type],
    )?;
    get_by_id(conn, id)
}

pub fn get_by_id(conn: &Connection, id: &str) -> AppResult<Document> {
    conn.query_row(
        "SELECT id, filename, original_path, stored_path, file_hash, file_size, contract_type,
                raw_text, page_count, processing_status, error_message, created_at, updated_at,
                EXISTS (SELECT 1 FROM document_baselines b WHERE b.document_id = documents.id)
         FROM documents WHERE id = ?1",
        params![id],
        |row| {
            Ok(Document {
                id: row.get(0)?,
                filename: row.get(1)?,
                original_path: row.get(2)?,
                stored_path: row.get(3)?,
                file_hash: row.get(4)?,
                file_size: row.get(5)?,
                contract_type: row.get(6)?,
                raw_text: row.get(7)?,
                page_count: row.get(8)?,
                processing_status: row.get(9)?,
                error_message: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
                is_baseline: row.get(13)?,
            })
        },
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => AppError::NotFound(format!("Document {id} not found")),
        other => AppError::Database(other),
    })
}

pub fn list_all(conn: &Connection) -> AppResult<Vec<Document>> {
    let mut stmt = conn.prepare(
        "SELECT id, filename, original_path, stored_path, file_hash, file_size, contract_type,
                raw_text, page_count, processing_status, error_message, created_at, updated_at,
                EXISTS (SELECT 1 FROM document_baselines b WHERE b.document_id = documents.id)
         FROM documents ORDER BY created_at DESC",
    )?;
    let docs = stmt
        .query_map([], |row| {
            Ok(Document {
                id: row.get(0)?,
                filename: row.get(1)?,
                original_path: row.get(2)?,
                stored_path: row.get(3)?,
                file_hash: row.get(4)?,
                file_size: row.get(5)?,
                contract_type: row.get(6)?,
                raw_text: row.get(7)?,
                page_count: row.get(8)?,
                processing_status: row.get(9)?,
                error_message: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
                is_baseline: row.get(13)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(docs)
}

#[cfg(test)]
pub fn update_text(conn: &Connection, id: &str, raw_text: &str, page_count: i32) -> AppResult<()> {
    let rows = conn.execute(
        "UPDATE documents SET raw_text = ?1, page_count = ?2, processing_status = 'extracted',
                updated_at = datetime('now')
         WHERE id = ?3",
        params![raw_text, page_count, id],
    )?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("Document {id} not found")));
    }
    Ok(())
}

pub fn update_status(conn: &Connection, id: &str, status: &str, error: Option<&str>) -> AppResult<()> {
    let rows = conn.execute(
        "UPDATE documents SET processing_status = ?1, error_message = ?2, updated_at = datetime('now')
         WHERE id = ?3",
        params![status, error, id],
    )?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("Document {id} not found")));
    }
    Ok(())
}

/// An analysis that was running when the app stopped never finishes, so at start-up a document
/// still marked "analyzing" goes back to "extracted" (Analyze is available again) with a message.
/// A document that an older version left on "error" after a failed analysis, with its text intact,
/// is put back to "extracted" too, keeping its message, so Analyze is not locked for good. Only a
/// failed text extraction has no text, so those stay on "error".
/// Returns how many documents were reset.
pub fn reset_interrupted(conn: &Connection) -> AppResult<usize> {
    let locked = conn.execute(
        "UPDATE documents SET processing_status = 'extracted', updated_at = datetime('now')
         WHERE processing_status = 'error' AND raw_text IS NOT NULL AND raw_text != ''",
        [],
    )?;
    Ok(locked + conn.execute(
        "UPDATE documents SET processing_status = 'extracted',
             error_message = 'The analysis was interrupted when the app stopped. Run it again.',
             updated_at = datetime('now')
         WHERE processing_status = 'analyzing'",
        [],
    )?)
}

/// Whether reports were written for a document.
pub fn has_reports(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM reports WHERE document_id = ?1)", params![id], |row| row.get(0))?)
}

/// The stored files of all documents.
pub fn stored_paths(conn: &Connection) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT stored_path FROM documents")?;
    let paths = stmt.query_map([], |row| row.get(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(paths)
}

/// Deletes a document with everything read from it. Foreign keys take most of it along. A
/// comparison quotes both of its documents, so it goes with either one.
/// Call it inside a transaction.
pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute("DELETE FROM comparisons WHERE document_a_id = ?1 OR document_b_id = ?1", params![id])?;
    let rows = conn.execute("DELETE FROM documents WHERE id = ?1", params![id])?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("Document {id} not found")));
    }
    Ok(())
}

/// Earlier versions kept a comparison with a deleted document, and its quotes, without the document.
pub fn drop_lost_comparisons(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "DELETE FROM comparisons WHERE document_b_id IS NULL AND comparison_type IN ('exact_words', 'document_vs_document')",
        [],
    )?;
    Ok(())
}

pub fn get_stats(conn: &Connection) -> AppResult<DocumentStats> {
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))?;
    let analyzed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE processing_status = 'analyzed'",
        [],
        |row| row.get(0),
    )?;
    let pending: i64 = conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE processing_status IN ('pending', 'extracted')",
        [],
        |row| row.get(0),
    )?;
    let failed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE processing_status = 'error'",
        [],
        |row| row.get(0),
    )?;
    Ok(DocumentStats {
        total,
        analyzed,
        pending,
        failed,
    })
}

#[derive(Debug, Serialize)]
pub struct DocumentStats {
    pub total: i64,
    pub analyzed: i64,
    pub pending: i64,
    pub failed: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn test_db() -> Database {
        Database::in_memory().expect("Failed to create test DB")
    }

    fn sample_create() -> CreateDocument {
        CreateDocument {
            filename: "test-nda.pdf".to_string(),
            original_path: "/tmp/test-nda.pdf".to_string(),
            stored_path: "/data/docs/abc.pdf".to_string(),
            file_hash: "abc123hash".to_string(),
            file_size: 1024,
            contract_type: "nda".to_string(),
        }
    }

    #[test]
    fn a_stopped_analysis_goes_back_to_extracted_at_start_up() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let running = insert(&conn, &sample_create()).unwrap();
        update_status(&conn, &running.id, "analyzing", None).unwrap();
        let other = insert(&conn, &sample_create()).unwrap();
        update_status(&conn, &other.id, "analyzed", None).unwrap();
        // An older version left this one on "error" after a failed analysis; its text is intact.
        let locked = insert(&conn, &sample_create()).unwrap();
        update_text(&conn, &locked.id, "Some text.", 1).unwrap();
        update_status(&conn, &locked.id, "error", Some("The model refused")).unwrap();
        // A failed text extraction has no text and stays on "error".
        let no_text = insert(&conn, &sample_create()).unwrap();
        update_status(&conn, &no_text.id, "error", Some("Could not read the PDF")).unwrap();
        assert_eq!(reset_interrupted(&conn).unwrap(), 2);
        let l = get_by_id(&conn, &locked.id).unwrap();
        assert_eq!(l.processing_status, "extracted");
        assert_eq!(l.error_message.as_deref(), Some("The model refused"));
        assert_eq!(get_by_id(&conn, &no_text.id).unwrap().processing_status, "error");
        let after = get_by_id(&conn, &running.id).unwrap();
        assert_eq!(after.processing_status, "extracted");
        assert!(after.error_message.unwrap().contains("interrupted"));
        assert_eq!(get_by_id(&conn, &other.id).unwrap().processing_status, "analyzed");
    }

    #[test]
    fn test_insert_and_get() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let doc = insert(&conn, &sample_create()).unwrap();
        assert_eq!(doc.filename, "test-nda.pdf");
        assert_eq!(doc.processing_status, "pending");

        let fetched = get_by_id(&conn, &doc.id).unwrap();
        assert_eq!(fetched.id, doc.id);
    }

    #[test]
    fn test_list_all() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        insert(&conn, &sample_create()).unwrap();
        insert(&conn, &CreateDocument {
            filename: "lease.pdf".to_string(),
            ..sample_create()
        }).unwrap();

        let docs = list_all(&conn).unwrap();
        assert_eq!(docs.len(), 2);
    }

    #[test]
    fn test_update_text() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let doc = insert(&conn, &sample_create()).unwrap();

        update_text(&conn, &doc.id, "Extracted text content", 3).unwrap();
        let updated = get_by_id(&conn, &doc.id).unwrap();
        assert_eq!(updated.raw_text.as_deref(), Some("Extracted text content"));
        assert_eq!(updated.page_count, Some(3));
        assert_eq!(updated.processing_status, "extracted");
    }

    #[test]
    fn test_update_status() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let doc = insert(&conn, &sample_create()).unwrap();

        update_status(&conn, &doc.id, "error", Some("PDF corrupted")).unwrap();
        let updated = get_by_id(&conn, &doc.id).unwrap();
        assert_eq!(updated.processing_status, "error");
        assert_eq!(updated.error_message.as_deref(), Some("PDF corrupted"));
    }

    #[test]
    fn test_delete() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let doc = insert(&conn, &sample_create()).unwrap();
        delete(&conn, &doc.id).unwrap();
        assert!(get_by_id(&conn, &doc.id).is_err());
    }

    #[test]
    fn deleting_a_document_takes_comparisons_that_name_it_and_leaves_the_others() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let [gone, kept, third] = [0, 1, 2].map(|_| insert(&conn, &sample_create()).unwrap().id);
        for (a, b) in [(&gone, &kept), (&kept, &gone), (&kept, &third)] {
            conn.execute(
                "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences)
                 VALUES (?1 || ?2, ?1, ?2, 'document', '[]')",
                [a, b],
            ).unwrap();
        }
        delete(&conn, &gone).unwrap();
        assert!(get_by_id(&conn, &gone).is_err() && get_by_id(&conn, &kept).is_ok());
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM comparisons", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 1);
        let named: i64 = conn.query_row(
            "SELECT COUNT(*) FROM comparisons WHERE document_a_id = ?1 OR document_b_id = ?1",
            [&gone],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(named, 0);
    }

    #[test]
    fn test_get_stats() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        insert(&conn, &sample_create()).unwrap();
        let stats = get_stats(&conn).unwrap();
        assert_eq!(stats.total, 1);
        assert_eq!(stats.pending, 1);
    }

    #[test]
    fn test_not_found() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let result = get_by_id(&conn, "nonexistent");
        assert!(result.is_err());
    }

    #[test]
    fn a_comparison_left_without_its_second_document_goes_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let [a, b] = [0, 1].map(|_| insert(&conn, &sample_create()).unwrap().id);
        for (id, second, kind) in [
            ("lost", None, "exact_words"),
            ("old and lost", None, "document_vs_document"),
            ("whole", Some(&b), "exact_words"),
            ("with a template", None, "document_vs_template"),
        ] {
            conn.execute(
                "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences) VALUES (?1, ?2, ?3, ?4, '[]')",
                params![id, a, second, kind],
            ).unwrap();
        }
        drop(conn);
        drop(db);
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let mut left = conn.prepare("SELECT id FROM comparisons ORDER BY id").unwrap();
        let left: Vec<String> = left.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(left, ["whole", "with a template"]);
    }
}
