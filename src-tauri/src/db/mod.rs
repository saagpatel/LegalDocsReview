pub(crate) mod migrations;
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

/// Folds the write-ahead log into the database file and empties it, so that text deleted just now is
/// not left in the log. The delete itself is done by then, so a failure is only logged.
pub(crate) fn empty_log(conn: &Connection) {
    // The first column is 1 when something else was using the database, which is no error to SQLite.
    match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, i64>(0)) {
        Ok(0) => {}
        Ok(_) => log::warn!("delete: the write-ahead log was not emptied, the database was busy"),
        Err(e) => log::warn!("delete: the write-ahead log was not emptied: {e}"),
    }
}

pub struct Database {
    pub conn: Mutex<Connection>,
}

impl Database {
    pub fn new(path: &Path) -> AppResult<Self> {
        let conn = Connection::open(path)?;
        // secure_delete overwrites what is deleted. Without it, the text of a deleted contract
        // stays readable in the database file until its space is used again.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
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
