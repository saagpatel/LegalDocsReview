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

pub fn move_stored(conn: &Connection, id: &str, stored_path: &str) -> AppResult<()> {
    conn.execute("UPDATE documents SET stored_path = ?1 WHERE id = ?2", params![stored_path, id])?;
    Ok(())
}

/// The stored files of every other document.
pub fn other_stored_paths(conn: &Connection, id: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT stored_path FROM documents WHERE id <> ?1")?;
    let paths = stmt.query_map(params![id], |row| row.get(0))?.collect::<Result<Vec<_>, _>>()?;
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

    /// Gives a document a row in every table that is about documents.
    fn fill(conn: &Connection, id: &str) {
        crate::db::pages::store_extraction(conn, id, "one two", Some(2), &["one".into(), "two".into()]).unwrap();
        crate::db::reports::insert(conn, id, "full_analysis", "text", "text").unwrap();
        crate::db::baselines::mark(conn, id).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO extractions (id, document_id, ai_provider, contract_type, extracted_data)
                 VALUES ('e-{id}', '{id}', 'ollama', 'lease', '{{}}');
             INSERT INTO risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, ai_provider)
                 VALUES ('r-{id}', '{id}', 'e-{id}', 1, 'low', '[]', 'ollama');
             INSERT INTO page_backfill_failed (document_id) VALUES ('{id}');"
        ))
        .unwrap();
    }

    fn count(conn: &Connection, table: &str, condition: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE {condition}");
        conn.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    /// How many rows name this document, for each column in the database that holds a document.
    fn rows_of(conn: &Connection, id: &str) -> Vec<(String, i64)> {
        let sql = "SELECT m.name, f.\"from\" FROM sqlite_master m, pragma_foreign_key_list(m.name) f
             WHERE m.type = 'table' AND f.\"table\" = 'documents'";
        let mut stmt = conn.prepare(sql).unwrap();
        let columns = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
        columns
            .map(|c| c.unwrap())
            .map(|(table, column)| (format!("{table}.{column}"), count(conn, &table, &format!("{column} = '{id}'"))))
            .collect()
    }

    #[test]
    fn deleting_a_document_takes_all_that_belongs_to_it_and_nothing_else() {
        let db = test_db();
        let conn = db.conn.lock().unwrap();
        let [gone, kept, third] = [0, 1, 2].map(|_| insert(&conn, &sample_create()).unwrap().id);
        fill(&conn, &gone);
        fill(&conn, &kept);
        for (a, b) in [(&gone, &kept), (&kept, &gone), (&kept, &third)] {
            let sql = "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences)
                 VALUES (?1 || ?2, ?1, ?2, 'document', '[]')";
            conn.execute(sql, [a, b]).unwrap();
        }
        let before = rows_of(&conn, &gone);
        assert_eq!(before.len(), 8, "a new table with a document in it: fill it in this test");
        assert!(before.iter().all(|(_, n)| *n > 0), "{before:?}");

        delete(&conn, &gone).unwrap();

        assert!(get_by_id(&conn, &gone).is_err() && get_by_id(&conn, &kept).is_ok());
        let after = rows_of(&conn, &gone);
        assert!(after.iter().all(|(_, n)| *n == 0), "{after:?}");
        for (table, left) in [("comparisons", 1), ("document_pages", 2), ("reports", 1)] {
            assert_eq!(count(&conn, table, "1"), left, "{table}");
        }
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
}
