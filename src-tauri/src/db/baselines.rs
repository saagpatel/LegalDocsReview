//! Baselines: contracts marked as the standard that others are compared with.

use rusqlite::{params, Connection};

use crate::error::AppResult;

/// Mark a stored contract as a baseline. Marking it again changes nothing.
pub fn mark(conn: &Connection, document_id: &str) -> AppResult<()> {
    super::documents::get_by_id(conn, document_id)?;
    conn.execute("INSERT OR IGNORE INTO document_baselines (document_id) VALUES (?1)", params![document_id])?;
    Ok(())
}

/// Take the mark away. The contract, its results and its comparisons stay. Without a mark nothing
/// changes.
pub fn unmark(conn: &Connection, document_id: &str) -> AppResult<()> {
    super::documents::get_by_id(conn, document_id)?;
    conn.execute("DELETE FROM document_baselines WHERE document_id = ?1", params![document_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{documents, Database};

    #[test]
    fn a_marked_contract_says_so_everywhere_and_a_missing_one_is_an_error() {
        let db = Database::in_memory().unwrap();
        let text = [vec!["The Tenant pays rent.".to_string()]];
        let id = crate::testsupport::ingest(&db, "mark", &text, "lease");
        let other = crate::testsupport::ingest(&db, "other", &text, "lease");
        let conn = db.conn.lock().unwrap();
        assert!(!documents::get_by_id(&conn, &id).unwrap().is_baseline);
        mark(&conn, &id).unwrap();
        mark(&conn, &id).unwrap();
        assert!(documents::get_by_id(&conn, &id).unwrap().is_baseline);
        assert!(!documents::get_by_id(&conn, &other).unwrap().is_baseline);
        let marked: Vec<String> = documents::list_all(&conn).unwrap().into_iter().filter(|d| d.is_baseline).map(|d| d.id).collect();
        assert_eq!(marked, [id.as_str()], "and no other contract");
        assert!(mark(&conn, "missing").is_err());
        documents::delete(&conn, &id).unwrap();
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM document_baselines", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "the mark goes with its contract");
    }

    #[test]
    fn taking_a_mark_away_takes_only_that_mark() {
        let db = Database::in_memory().unwrap();
        let text = [vec!["The Tenant pays rent.".to_string()]];
        let (a, b) = (crate::testsupport::ingest(&db, "a", &text, "lease"), crate::testsupport::ingest(&db, "b", &text, "lease"));
        let conn = db.conn.lock().unwrap();
        let count = |table: &str| -> i64 { conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap() };
        mark(&conn, &a).unwrap();
        mark(&conn, &b).unwrap();
        conn.execute(
            "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences) VALUES ('c', ?1, ?2, 'exact_words', '{}')",
            params![a, b],
        )
        .unwrap();
        let before = (count("documents"), count("document_pages"), count("comparisons"));
        unmark(&conn, &a).unwrap();
        unmark(&conn, &a).unwrap();
        assert_eq!((count("documents"), count("document_pages"), count("comparisons")), before);
        assert!(!documents::get_by_id(&conn, &a).unwrap().is_baseline);
        assert!(documents::get_by_id(&conn, &b).unwrap().is_baseline);
        mark(&conn, &a).unwrap();
        assert!(documents::get_by_id(&conn, &a).unwrap().is_baseline, "and it can be put back");
        assert!(unmark(&conn, "missing").is_err());
    }
}
