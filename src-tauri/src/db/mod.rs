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
#[cfg(test)]
use std::path::Path;
use std::sync::Mutex;

use crate::data_folder::DataFolder;
use crate::error::{AppError, AppResult};
use crate::only_one::{self, InUse};

const FILE: &str = "legal_docs_review.db";

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    _in_use: Option<InUse>,
}

/// Whether the file that SQLite has opened is not the one its path leads to now.
#[cfg(unix)]
fn has_moved(conn: &Connection) -> AppResult<bool> {
    use rusqlite::ffi;
    let mut moved: std::os::raw::c_int = 0;
    // SAFETY: the connection is open, and for this question SQLite writes one int to the address.
    let answer = unsafe { ffi::sqlite3_file_control(conn.handle(), c"main".as_ptr(), ffi::SQLITE_FCNTL_HAS_MOVED, (&raw mut moved).cast()) };
    if answer == ffi::SQLITE_OK { Ok(moved != 0) } else { Err(rusqlite::Error::SqliteFailure(ffi::Error::new(answer), None).into()) }
}

#[cfg(not(unix))]
fn has_moved(_conn: &Connection) -> AppResult<bool> {
    Ok(false)
}

/// Whether the path leads to the database in the open folder, and SQLite has opened that one.
pub fn is_in_place(folder: &DataFolder, conn: &Connection) -> AppResult<bool> {
    Ok(folder.holds(FILE)? && !has_moved(conn)?)
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    /// SQLite opens its files by their paths. So before its first statement the app looks whether another
    /// folder is there by now.
    pub fn open(in_use: InUse) -> AppResult<Self> {
        match Connection::open(in_use.folder.path.join(FILE)) {
            Ok(conn) if is_in_place(&in_use.folder, &conn)? => Self::start(conn, Some(in_use)),
            Err(error) if in_use.folder.holds(only_one::LOCK)? => Err(error.into()),
            _ => Err(AppError::Validation("The data folder was moved while the app started. Please open the app again.".into())),
        }
    }

    #[cfg(test)]
    pub fn new(path: &Path) -> AppResult<Self> {
        Self::start(Connection::open(path)?, None)
    }

    fn start(conn: Connection, in_use: Option<InUse>) -> AppResult<Self> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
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
