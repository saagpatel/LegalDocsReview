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

/// Empties the write-ahead log, which can still hold text that was just deleted. The delete itself is
/// done already, so it is no error when this fails, for example because another program is reading.
pub(crate) fn empty_log(conn: &Connection) {
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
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
    use crate::documents::store;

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

    #[test]
    fn the_text_of_a_deleted_document_or_template_is_in_no_file_of_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("app.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        // Long enough for pages of its own.
        let text = |words: &str| format!("{words} ").repeat(2000);
        let new = documents::CreateDocument {
            filename: "a.pdf".into(),
            original_path: "/x/a.pdf".into(),
            stored_path: String::new(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        };
        let [gone, _kept] = ["secret rent", "another rent"].map(|words| {
            let id = documents::insert(&conn, &new).unwrap().id;
            documents::update_text(&conn, &id, &text(words), 1).unwrap();
            id
        });
        let template = templates::insert(&conn, "T", "lease", None, &text("secret standard")).unwrap();
        // First in the database file itself, so that deleting has to overwrite it there.
        empty_log(&conn);
        for words in ["secret rent", "secret standard", "another rent"] {
            assert_eq!(files_with(dir.path(), words), ["app.db"], "{words}");
        }

        store::forget(&conn, &gone).unwrap();
        assert!(files_with(dir.path(), "secret rent").is_empty());
        templates::delete(&conn, &template.id).unwrap();
        assert!(files_with(dir.path(), "secret standard").is_empty());
        assert_eq!(files_with(dir.path(), "another rent"), ["app.db"]);
    }
}
