pub(crate) mod migrations;
pub(crate) mod baselines;
pub(crate) mod documents;
pub(crate) mod extractions;
pub(crate) mod risk_assessments;
pub(crate) mod templates;
pub(crate) mod comparisons;
pub(crate) mod reports;
pub(crate) mod settings;
pub(crate) mod pages;
#[cfg(test)]
mod fixture_tests;

use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

use crate::error::AppResult;
use crate::only_one::InUse;

/// Empties the log of the database, which can still hold text that was just deleted. To be called after
/// the delete is saved. Returns what the person has to know when that does not work, because another
/// program is using the database. It waits up to five seconds for that one.
pub fn empty_log(conn: &Connection) -> Option<String> {
    // The first column is 1 when somebody was in the way, which is no error to SQLite.
    let blocked = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, bool>(0));
    let is_empty = matches!(blocked, Ok(false));
    (!is_empty).then(|| "Its text may still be in the app's database for a while, because another program is using that.".into())
}

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    _in_use: Option<InUse>,
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    pub fn open(path: &Path, in_use: InUse) -> AppResult<Self> {
        Self::start(path, Some(in_use))
    }

    #[cfg(test)]
    pub fn new(path: &Path) -> AppResult<Self> {
        Self::start(path, None)
    }

    fn start(path: &Path, in_use: Option<InUse>) -> AppResult<Self> {
        let conn = Connection::open(path)?;
        // secure_delete overwrites what is deleted. Without it, the text of a deleted contract stays
        // readable in the database file until its space is used again.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
            _in_use: in_use,
        };
        db.run_migrations()?;
        {
            let conn = db.conn.lock().expect("db lock poisoned");
            // Failing to tidy old statuses must not stop the app from starting.
            if let Err(e) = self::documents::reset_interrupted(&conn) {
                log::warn!("start-up: could not reset stopped analyses: {e}");
            }
            if let Err(e) = self::documents::drop_lost_comparisons(&conn) {
                log::warn!("start-up: could not remove comparisons with deleted documents: {e}");
            }
        }
        Ok(db)
    }

    #[cfg(test)]
    pub fn in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
            _in_use: None,
        };
        db.run_migrations()?;
        Ok(db)
    }

    fn run_migrations(&self) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        migrations::run(&conn)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The names of the files in the folder that contain these words.
    fn files_with(folder: &Path, words: &str) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| std::fs::read(entry.path()).unwrap().windows(words.len()).any(|w| w == words.as_bytes()))
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        found.sort();
        found
    }

    /// Long enough for pages of its own.
    fn text(words: &str) -> String {
        format!("{words} ").repeat(2000)
    }

    fn document(conn: &Connection, words: &str) -> String {
        let new = documents::CreateDocument {
            filename: "a.pdf".into(),
            original_path: "/x/a.pdf".into(),
            stored_path: String::new(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        };
        let id = documents::insert(conn, &new).unwrap().id;
        pages::store_extraction(conn, &id, &text(words), Some(1), &[text(words)]).unwrap();
        id
    }

    #[test]
    fn the_text_of_a_deleted_document_or_template_is_in_no_file_of_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("app.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let [gone, _kept] = ["secret rent", "another rent"].map(|words| document(&conn, words));
        let template = templates::insert(&conn, "T", "lease", None, &text("secret standard")).unwrap();
        // First in the database file itself, so that deleting has to overwrite it there.
        assert_eq!(empty_log(&conn), None);
        for words in ["secret rent", "secret standard", "another rent"] {
            assert_eq!(files_with(dir.path(), words), ["app.db"], "{words}");
        }
        assert_eq!(documents::delete_for_good(&conn, &gone).unwrap(), None);
        assert!(files_with(dir.path(), "secret rent").is_empty());
        assert_eq!(templates::delete_for_good(&conn, &template.id).unwrap(), None);
        assert!(files_with(dir.path(), "secret standard").is_empty());
        assert_eq!(files_with(dir.path(), "another rent"), ["app.db"]);
    }

    #[test]
    fn another_program_that_reads_the_database_is_said_and_the_next_delete_catches_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        conn.busy_timeout(Duration::from_millis(50)).unwrap();
        let [first, second] = ["secret rent", "another rent"].map(|words| document(&conn, words));
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN; SELECT COUNT(*) FROM documents;").unwrap();
        let note = documents::delete_for_good(&conn, &first).unwrap().unwrap();
        assert!(note.contains("another program"), "{note}");
        assert!(documents::get_by_id(&conn, &first).is_err());
        assert!(!files_with(dir.path(), "secret rent").is_empty());
        other.execute_batch("COMMIT").unwrap();
        assert_eq!(documents::delete_for_good(&conn, &second).unwrap(), None);
        assert!(files_with(dir.path(), "secret rent").is_empty());
    }
}
