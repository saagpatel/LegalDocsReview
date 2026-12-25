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

use rusqlite::{Connection, OpenFlags};
#[cfg(test)]
use std::path::Path;
use std::sync::Mutex;

use crate::data_folder::DataFolder;
use crate::error::{AppError, AppResult};
use crate::only_one::InUse;

const FILE: &str = "legal_docs_review.db";

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    in_use: Option<InUse>,
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    /// Nothing is written before it is sure that this is the database in the locked folder.
    pub fn open(in_use: InUse) -> AppResult<Self> {
        let folder = &in_use.folder;
        // A link in its place could lead to the database of another installation.
        let conn = Connection::open_with_flags(folder.path.join(FILE), OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        if !folder.holds(FILE)? {
            return Err(AppError::Validation("The data folder was moved while the app started. Please open the app again.".into()));
        }
        Self::start(conn, Some(in_use))
    }

    /// The folder this database is in.
    pub fn folder(&self) -> &DataFolder {
        self.folder_if_any().expect("only a test has a database without its folder")
    }

    pub fn folder_if_any(&self) -> Option<&DataFolder> {
        self.in_use.as_ref().map(|in_use| &in_use.folder)
    }

    #[cfg(test)]
    pub fn new(path: &Path) -> AppResult<Self> {
        Self::start(Connection::open(path)?, None)
    }

    fn start(conn: Connection, in_use: Option<InUse>) -> AppResult<Self> {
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
