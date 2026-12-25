use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::documents::{self, CreateDocument, Document};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub contract_type: String,
    pub description: Option<String>,
    pub raw_text: String,
    pub extracted_data: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub fn insert(conn: &Connection, name: &str, contract_type: &str, description: Option<&str>, raw_text: &str) -> AppResult<Template> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO templates (id, name, contract_type, description, raw_text) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, name, contract_type, description, raw_text],
    )?;
    get_by_id(conn, &id)
}

fn get_by_id(conn: &Connection, id: &str) -> AppResult<Template> {
    conn.query_row(
        "SELECT id, name, contract_type, description, raw_text, extracted_data, created_at, updated_at
         FROM templates WHERE id = ?1",
        params![id],
        |row| {
            Ok(Template {
                id: row.get(0)?,
                name: row.get(1)?,
                contract_type: row.get(2)?,
                description: row.get(3)?,
                raw_text: row.get(4)?,
                extracted_data: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
            })
        },
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => AppError::NotFound(format!("Template {id} not found")),
        other => AppError::Database(other),
    })
}

pub fn list_all(conn: &Connection) -> AppResult<Vec<Template>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, contract_type, description, raw_text, extracted_data, created_at, updated_at
         FROM templates ORDER BY name",
    )?;
    let results = stmt
        .query_map([], |row| {
            Ok(Template {
                id: row.get(0)?,
                name: row.get(1)?,
                contract_type: row.get(2)?,
                description: row.get(3)?,
                raw_text: row.get(4)?,
                extracted_data: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(results)
}

/// Deletes a template so that its text is overwritten too. Returns what the person has to know if that
/// has to wait.
pub fn delete_for_good(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    delete(conn, id)?;
    Ok(super::wipe_deleted(conn))
}

fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    let rows = conn.execute("DELETE FROM templates WHERE id = ?1", params![id])?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("Template {id} not found")));
    }
    Ok(())
}

/// Copies a template into the contracts and marks the copy as a baseline. The template stays. The copy
/// is pasted text without a file, so its paths are empty and its page numbers are not known.
pub fn copy_as_baseline(conn: &Connection, id: &str) -> AppResult<Document> {
    let template = get_by_id(conn, id)?;
    let tx = conn.unchecked_transaction()?;
    let copy = documents::insert_as(&tx, &uuid::Uuid::new_v4().to_string(), &CreateDocument {
        filename: template.name,
        original_path: String::new(),
        stored_path: String::new(),
        file_hash: String::new(),
        file_size: template.raw_text.len() as i64,
        contract_type: template.contract_type,
    })?;
    tx.execute(
        "UPDATE documents SET raw_text = ?1, processing_status = 'extracted' WHERE id = ?2",
        params![template.raw_text, copy.id],
    )?;
    super::baselines::mark(&tx, &copy.id)?;
    let copy = documents::get_by_id(&tx, &copy.id)?;
    tx.commit()?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::documents::store;

    #[test]
    fn a_template_is_copied_as_a_baseline_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("legal_docs_review.db")).unwrap();
        let (template, copy) = {
            let conn = db.conn.lock().unwrap();
            let template = insert(&conn, "Standard lease", "lease", Some("For flats"), "Rent is due monthly.").unwrap();
            let copy = copy_as_baseline(&conn, &template.id).unwrap();
            (template, copy)
        };
        assert_eq!((copy.filename.as_str(), copy.contract_type.as_str(), copy.is_baseline), ("Standard lease", "lease", true));
        assert_eq!((copy.raw_text.as_deref(), copy.processing_status.as_str()), (Some("Rent is due monthly."), "extracted"));
        // It can be compared, and the comparison says that there are no pages.
        let other = crate::testsupport::ingest(&db, "template", &[vec!["Rent is due weekly.".to_string()]], "lease");
        let compared = tauri::async_runtime::block_on(crate::analysis::compare::compare_documents(&db, &copy.id, &other)).unwrap();
        assert!(compared.differences.contains("Standard lease: the pages are not stored, only the text."), "{}", compared.differences);
        // Deleting the copy touches no file and leaves the template.
        let data = crate::data_folder::DataFolder::open(dir.path()).unwrap();
        let conn = db.conn.lock().unwrap();
        assert_eq!(store::forget(&conn, &copy.id, &data).unwrap().clean_up(), None);
        assert_eq!(get_by_id(&conn, &template.id).unwrap().raw_text, "Rent is due monthly.");
        assert!(copy_as_baseline(&conn, "missing").is_err());
    }

    #[test]
    fn a_copy_that_cannot_be_marked_is_not_kept() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let template = insert(&conn, "T", "lease", None, "Rent.").unwrap();
        conn.execute_batch("CREATE TRIGGER no BEFORE INSERT ON document_baselines BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
        assert!(copy_as_baseline(&conn, &template.id).is_err());
        assert!(documents::list_all(&conn).unwrap().is_empty());
    }
}
