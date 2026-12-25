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

fn moved() -> AppError {
    AppError::Validation("The data folder was moved while the app started. Please open the app again.".into())
}

/// Opens the database by its path, because SQLite needs one. It is made in the open folder first,
/// which also refuses a link, so SQLite makes nothing anywhere else.
fn connect(folder: &DataFolder) -> AppResult<Connection> {
    folder.open_or_create(FILE)?;
    let opened = Connection::open_with_flags(folder.path.join(FILE), OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE);
    opened.map_err(|error| if folder.holds(FILE).unwrap_or(false) { error.into() } else { moved() })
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

/// The path must lead to the file in the open folder, and SQLite must have opened that one.
fn must_be_in(folder: &DataFolder, conn: &Connection) -> AppResult<()> {
    if folder.holds(FILE)? && !has_moved(conn)? { Ok(()) } else { Err(moved()) }
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    /// No contract and no status is written before it is sure that the database and its log are those
    /// in the locked folder. SQLite opens the log by its path, at the first statement. If another
    /// folder is there just then, an empty log or its index can be left in that one. When it is closed
    /// then, SQLite sees that its file has moved and does not write the other log into it.
    pub fn open(in_use: InUse) -> AppResult<Self> {
        Self::open_while(in_use, || ())
    }

    /// `meanwhile` is what happens on the disk between opening the database and its log.
    fn open_while(in_use: InUse, meanwhile: impl FnOnce()) -> AppResult<Self> {
        let conn = connect(&in_use.folder)?;
        must_be_in(&in_use.folder, &conn)?;
        meanwhile();
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
        must_be_in(&in_use.folder, &conn)?;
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::only_one;
    use std::fs;
    use std::path::PathBuf;

    /// A data folder that is locked, and another installation with an analysis under way.
    fn locked_and_other(dir: &Path) -> (InUse, PathBuf, PathBuf) {
        let [first, live, other] = ["first", "live", "other"].map(|name| dir.join(name));
        drop(only_one::open(&first).unwrap());
        let db = only_one::open(&live).unwrap();
        db.conn.lock().unwrap().execute_batch("INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, processing_status)
            VALUES ('d', 'Lease.pdf', '', '', '', 1, 'lease', 'analyzing');").unwrap();
        // As a crash leaves it: the document is only in the log.
        fs::create_dir(&other).unwrap();
        for name in [FILE.to_string(), format!("{FILE}-wal")] {
            fs::copy(live.join(&name), other.join(&name)).unwrap();
        }
        (only_one::lock(&first).unwrap(), first, other)
    }

    fn in_folder(folder: &Path) -> Connection {
        Connection::open(folder.join(FILE)).unwrap()
    }

    fn swap(first: &Path, other: &Path) {
        let between = first.with_extension("between");
        fs::rename(first, &between).unwrap();
        fs::rename(other, first).unwrap();
        fs::rename(&between, other).unwrap();
    }

    #[test]
    fn a_folder_that_comes_after_the_database_was_opened_gets_nothing_written() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, other) = locked_and_other(dir.path());
        let refused = Database::open_while(in_use, || swap(&first, &other)).err().unwrap();
        assert!(refused.to_string().contains("was moved"), "{refused}");
        let (status, documents): (String, i64) = in_folder(&first).query_row("SELECT processing_status, COUNT(*) FROM documents", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!((status.as_str(), documents), ("analyzing", 1));
        // Both are whole and open again, each with its own content.
        swap(&first, &other);
        let own: i64 = only_one::open(&first).unwrap().conn.lock().unwrap().query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0)).unwrap();
        assert_eq!(own, 0);
        only_one::open(&other).unwrap();
    }

    #[test]
    fn folders_that_change_places_and_back_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, other) = locked_and_other(dir.path());
        let own = connect(&in_use.folder).unwrap();
        must_be_in(&in_use.folder, &own).unwrap();
        // SQLite opens the database while the other folder is there.
        swap(&first, &other);
        let wrong = in_folder(&in_use.folder.path);
        swap(&first, &other);
        assert!(in_use.folder.holds(FILE).unwrap(), "the path alone shows nothing");
        assert!(must_be_in(&in_use.folder, &wrong).is_err());
    }

    #[test]
    fn a_folder_without_a_database_that_comes_in_between_stays_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, _) = locked_and_other(dir.path());
        fs::rename(&first, dir.path().join("away")).unwrap();
        fs::create_dir(&first).unwrap();
        assert!(Database::open(in_use).err().unwrap().to_string().contains("was moved"));
        assert_eq!(fs::read_dir(&first).unwrap().count(), 0);
    }
}
