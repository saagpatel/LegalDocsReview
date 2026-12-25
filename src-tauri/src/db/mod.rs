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

use crate::data_folder::DataFolder;
use crate::error::AppResult;
use crate::only_one::{moved, InUse, DATABASE};

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    in_use: Option<InUse>,
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    pub fn open(path: &Path, in_use: InUse) -> AppResult<Self> {
        Self::start(path, Some(in_use))
    }

    /// The folder this database is in.
    pub fn folder(&self) -> &DataFolder {
        &self.in_use.as_ref().expect("only a test has a database without its folder").folder
    }

    #[cfg(test)]
    pub fn new(path: &Path) -> AppResult<Self> {
        Self::start(path, None)
    }

    fn start(path: &Path, in_use: Option<InUse>) -> AppResult<Self> {
        let conn = Connection::open(path)?;
        // Before anything is written: the database must be the one in the folder that is locked.
        // SQLite has followed all links when it opened the file, and knows its real path.
        if let Some(in_use) = &in_use {
            let file = std::fs::metadata(conn.path().unwrap_or_default())?;
            if !in_use.folder.holds(DATABASE, &file)? {
                return Err(moved());
            }
        }
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
            in_use,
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
            in_use: None,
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
