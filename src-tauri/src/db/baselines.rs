//! Baseline documents: a document can be marked as the standard others are compared with.
//! Templates from earlier versions become baseline documents once, at start-up.

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

pub fn set(conn: &Connection, document_id: &str, on: bool) -> AppResult<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM documents WHERE id = ?1",
        params![document_id],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Err(AppError::NotFound(format!("Document {document_id} not found")));
    }
    if on {
        conn.execute(
            "INSERT OR IGNORE INTO document_baselines (document_id) VALUES (?1)",
            params![document_id],
        )?;
    } else {
        conn.execute("DELETE FROM document_baselines WHERE document_id = ?1", params![document_id])?;
    }
    Ok(())
}

/// Turn every template that has not been moved yet into a baseline document. The old `templates`
/// table is left exactly as it was. A template is moved once, even if its document is deleted later.
pub fn migrate_templates(conn: &Connection) -> AppResult<usize> {
    let pending: Vec<(String, String, String, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, name, contract_type, raw_text, created_at FROM templates
             WHERE id NOT IN (SELECT template_id FROM migrated_templates) ORDER BY rowid",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let tx = conn.unchecked_transaction()?;
    for (template_id, name, contract_type, raw_text, created_at) in &pending {
        let doc_id = uuid::Uuid::new_v4().to_string();
        let hash = format!("{:x}", Sha256::digest(raw_text.as_bytes()));
        tx.execute(
            "INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size,
                                    contract_type, raw_text, page_count, processing_status, created_at, updated_at)
             VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, 1, 'extracted', ?8, ?8)",
            params![
                doc_id,
                name,
                format!("template:{template_id}"),
                hash,
                raw_text.len() as i64,
                contract_type,
                raw_text,
                created_at
            ],
        )?;
        tx.execute(
            "INSERT INTO document_pages (document_id, page_number, text) VALUES (?1, 1, ?2)",
            params![doc_id, raw_text],
        )?;
        tx.execute(
            "INSERT INTO document_baselines (document_id, source_template_id) VALUES (?1, ?2)",
            params![doc_id, template_id],
        )?;
        tx.execute("INSERT INTO migrated_templates (template_id) VALUES (?1)", params![template_id])?;
    }
    tx.commit()?;
    Ok(pending.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{documents, pages, Database};

    fn doc(conn: &Connection, name: &str) -> String {
        documents::insert(conn, &documents::CreateDocument {
            filename: name.into(),
            original_path: "/x".into(),
            stored_path: "/y".into(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        })
        .unwrap()
        .id
    }

    #[test]
    fn marking_and_unmarking_a_baseline() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let id = doc(&conn, "a.pdf");
        assert!(!documents::get_by_id(&conn, &id).unwrap().is_baseline);
        set(&conn, &id, true).unwrap();
        set(&conn, &id, true).unwrap();
        assert!(documents::get_by_id(&conn, &id).unwrap().is_baseline);
        assert!(documents::list_all(&conn).unwrap()[0].is_baseline);
        set(&conn, &id, false).unwrap();
        assert!(!documents::get_by_id(&conn, &id).unwrap().is_baseline);
        assert!(set(&conn, "missing", true).is_err());
    }

    #[test]
    fn templates_become_baseline_documents_once() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        conn.execute_batch(
            "INSERT INTO templates (id, name, contract_type, description, raw_text) VALUES
               ('t1', 'Standard lease', 'lease', NULL, 'The Tenant shall pay rent monthly.'),
               ('t2', 'Standard NDA', 'nda', 'House form', 'Each party shall keep secrets.');",
        )
        .unwrap();
        assert_eq!(migrate_templates(&conn).unwrap(), 2);
        let docs = documents::list_all(&conn).unwrap();
        assert_eq!(docs.len(), 2);
        assert!(docs.iter().all(|d| d.is_baseline && d.processing_status == "extracted"));
        let lease = docs.iter().find(|d| d.filename == "Standard lease").unwrap();
        assert_eq!(lease.raw_text.as_deref(), Some("The Tenant shall pay rent monthly."));
        assert_eq!(pages::list(&conn, &lease.id).unwrap()[0].text, "The Tenant shall pay rent monthly.");
        // The old table is untouched, and a second start-up adds nothing.
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM templates", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        assert_eq!(migrate_templates(&conn).unwrap(), 0);
        // Deleting a baseline document does not bring it back at the next start-up.
        documents::delete(&conn, &lease.id).unwrap();
        assert_eq!(migrate_templates(&conn).unwrap(), 0);
        assert_eq!(documents::list_all(&conn).unwrap().len(), 1);
    }
}
