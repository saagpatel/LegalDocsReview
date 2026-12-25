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

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use std::ffi::CStr;
use std::io::Write;
#[cfg(test)]
use std::path::Path;
use std::sync::Mutex;

use crate::data_folder::DataFolder;
use crate::error::{AppError, AppResult};
use crate::only_one::InUse;

/// The way SQLite opens files unless told otherwise.
const USUAL: &CStr = if cfg!(windows) { c"win32" } else { c"unix" };

const FILE: &str = "legal_docs_review.db";
/// What SQLite adds to it: the log, and the index of the log.
const LOG: &str = "legal_docs_review.db-wal";
const INDEX: &str = "legal_docs_review.db-shm";

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    in_use: Option<InUse>,
}

fn moved() -> AppError {
    AppError::Validation("The data folder was moved while the app started. Please open the app again.".into())
}

/// The one page of a database without tables, as SQLite writes it. It has no log yet, because not every
/// disk can keep one.
fn empty_database() -> [u8; 4096] {
    let mut page = [0; 4096];
    page[..16].copy_from_slice(b"SQLite format 3\0");
    // The size of a page, no log for writing and for reading, and four fixed numbers.
    page[16..24].copy_from_slice(&[0x10, 0, 1, 1, 0, 64, 32, 32]);
    page[31] = 1; // One page.
    // The table of contents, a leaf without entries, whose free space goes to the end of the page.
    page[100] = 0x0D;
    page[105] = 0x10;
    page
}

/// Opens the database by its path, because SQLite needs one. It is made in the open folder first,
/// which also refuses a link, so SQLite makes nothing anywhere else. It is never left empty: beside an
/// empty database SQLite deletes the log it finds by the path, and that could be another one's.
fn connect(folder: &DataFolder, vfs: &CStr) -> AppResult<Connection> {
    let mut file = folder.open_or_create(FILE)?;
    if file.metadata()?.len() == 0 {
        // A log that is left here belongs to a database that is gone. SQLite would drop it too.
        folder.open_or_create(LOG)?.set_len(0)?;
        file.write_all(&empty_database())?;
        file.sync_all()?;
    }
    drop(file);
    let opened = Connection::open_with_flags_and_vfs(folder.path.join(FILE), OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE, vfs);
    let conn = opened.map_err(|error| if folder.holds(FILE).unwrap_or(false) { error.into() } else { moved() })?;
    // Until it is sure whose log this is, closing must not write it into the database.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    Ok(conn)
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

/// Whether SQLite keeps a log here. Not every disk can hold what it needs for that. It then goes on
/// with a journal, which it makes for each change and opens by its path.
fn use_log(conn: &Connection) -> AppResult<bool> {
    let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    Ok(mode == "wal")
}

/// Closing would delete the log by its path, and that could be the one of another folder by then. So
/// the log stays, and is emptied.
fn keep_log_when_closing(conn: &Connection) -> AppResult<()> {
    use rusqlite::ffi;
    let mut keep: std::os::raw::c_int = 1;
    // SAFETY: the connection is open, and for this SQLite reads and writes one int at the address.
    let answer = unsafe { ffi::sqlite3_file_control(conn.handle(), c"main".as_ptr(), ffi::SQLITE_FCNTL_PERSIST_WAL, (&raw mut keep).cast()) };
    if answer != ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(answer), None).into());
    }
    Ok(conn.execute_batch("PRAGMA journal_size_limit=0;")?)
}

/// The path must lead to the file in the open folder, and SQLite must have opened that one.
fn must_be_in(folder: &DataFolder, conn: &Connection) -> AppResult<()> {
    if folder.holds(FILE)? && !has_moved(conn)? { Ok(()) } else { Err(moved()) }
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    /// No contract and no status is written before it is sure that the database and its log are those
    /// in the locked folder. SQLite opens the log by its path, at the first statement. If another
    /// folder is there just then, an empty log or its index can be left in that one.
    pub fn open(in_use: InUse) -> AppResult<Self> {
        Self::open_while(in_use, USUAL, || (), || ())
    }

    /// How SQLite opens files, and what happens on the disk between opening the database and its log, and
    /// right after that.
    fn open_while(in_use: InUse, vfs: &CStr, before_the_log: impl FnOnce(), after_it: impl FnOnce()) -> AppResult<Self> {
        let conn = connect(&in_use.folder, vfs)?;
        must_be_in(&in_use.folder, &conn)?;
        before_the_log();
        let has_log = use_log(&conn)?;
        conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
        after_it();
        // The log and its index are now open. They must be those of this folder, wherever its path leads.
        if has_log {
            for name in [LOG, INDEX] {
                if !in_use.folder.has_open(name)? {
                    return Err(moved());
                }
            }
            keep_log_when_closing(&conn)?;
        }
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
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
        for name in [FILE, LOG] {
            fs::copy(live.join(name), other.join(name)).unwrap();
        }
        (only_one::lock(&first).unwrap(), first, other)
    }

    fn in_folder(folder: &Path) -> Connection {
        Connection::open(folder.join(FILE)).unwrap()
    }

    /// How many documents and how many tables a database has, seen by nobody but SQLite.
    fn content(folder: &Path) -> (i64, i64) {
        let sum = "SELECT (SELECT COUNT(*) FROM documents), (SELECT COUNT(*) FROM sqlite_master)";
        in_folder(folder).query_row(sum, [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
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
        let refused = Database::open_while(in_use, USUAL, || swap(&first, &other), || ()).err().unwrap();
        assert!(refused.to_string().contains("was moved"), "{refused}");
        let (status, documents): (String, i64) = in_folder(&first).query_row("SELECT processing_status, COUNT(*) FROM documents", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!((status.as_str(), documents), ("analyzing", 1));
        // Both are whole and open again, each with its own content.
        swap(&first, &other);
        let own: i64 = only_one::open(&first).unwrap().conn.lock().unwrap().query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0)).unwrap();
        assert_eq!(own, 0);
        only_one::open(&other).unwrap();
    }

    /// SQLite opens the log of the other database and does not notice.
    #[test]
    fn folders_that_change_places_and_back_around_the_log_mix_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, other) = locked_and_other(dir.path());
        let swap = || swap(&first, &other);
        let refused = Database::open_while(in_use, USUAL, swap, swap).err().unwrap();
        assert!(refused.to_string().contains("was moved"), "{refused}");
        let ((own, own_tables), (others, other_tables)) = (content(&first), content(&other));
        assert_eq!((own, others, own_tables), (0, 1, other_tables));
    }

    /// SQLite would delete both by their paths, which can lead to another folder by then.
    #[test]
    fn closing_empties_the_log_and_deletes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        let db = only_one::open(&folder).unwrap();
        db.conn.lock().unwrap().execute_batch("CREATE TABLE own (a)").unwrap();
        assert!(fs::metadata(folder.join(LOG)).unwrap().len() > 0);
        drop(db);
        assert_eq!(fs::metadata(folder.join(LOG)).unwrap().len(), 0);
        assert!(folder.join(INDEX).exists());
        in_folder(&folder).query_row("SELECT COUNT(*) FROM own", [], |_| Ok(())).unwrap();
    }

    /// This way of opening files knows no index of a log, like some disks.
    const NO_LOG: &CStr = c"unix-dotfile";

    #[test]
    fn a_disk_on_which_the_database_can_keep_no_log_does_not_stop_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        fs::create_dir(&folder).unwrap();
        for start in 0..2 {
            let db = Database::open_while(only_one::lock(&folder).unwrap(), NO_LOG, || (), || ()).unwrap();
            let conn = db.conn.lock().unwrap();
            assert!(!use_log(&conn).unwrap());
            let kept: i64 = conn.query_row("SELECT COUNT(*) FROM settings WHERE key = 'mine'", [], |row| row.get(0)).unwrap();
            assert_eq!(kept, start);
            conn.execute_batch("INSERT OR REPLACE INTO settings (key, value) VALUES ('mine', 'a')").unwrap();
        }
        assert_eq!(fs::metadata(folder.join(LOG)).unwrap().len(), 0, "the first start makes it, and nobody writes to it");
    }

    #[test]
    fn a_folder_that_takes_the_place_of_the_locked_one_is_noticed_without_a_log_too() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, other) = locked_and_other(dir.path());
        // Without the log that is left from a crash.
        assert_eq!(content(&other).0, 1);
        swap(&first, &other);
        let refused = Database::open_while(in_use, NO_LOG, || (), || ()).err().unwrap();
        assert!(refused.to_string().contains("was moved"), "{refused}");
        assert_eq!(content(&first).0, 1);
    }

    /// Beside an empty database SQLite deletes the log it finds.
    #[test]
    fn a_first_start_takes_no_log_from_a_folder_that_comes_in_between() {
        let dir = tempfile::tempdir().unwrap();
        let (_, first, other) = locked_and_other(dir.path());
        let new = dir.path().join("new");
        fs::create_dir(&new).unwrap();
        let in_use = only_one::lock(&new).unwrap();
        assert!(Database::open_while(in_use, USUAL, || swap(&new, &other), || ()).is_err());
        assert_eq!(content(&new).0, 1);
        drop(first);
    }

    #[test]
    fn a_first_start_a_second_one_and_one_after_a_crash_keep_what_is_theirs() {
        let dir = tempfile::tempdir().unwrap();
        // A log without its database is not taken for one of the new database.
        let (_, _, other) = locked_and_other(dir.path());
        let new = dir.path().join("new");
        fs::create_dir(&new).unwrap();
        fs::copy(other.join(LOG), new.join(LOG)).unwrap();
        for _ in 0..2 {
            let db = only_one::open(&new).unwrap();
            let sound: String = db.conn.lock().unwrap().query_row("PRAGMA integrity_check", [], |row| row.get(0)).unwrap();
            assert_eq!(sound, "ok");
        }
        assert_eq!(content(&new).0, 0);
        // The document that is only in the log is still there.
        drop(only_one::open(&other).unwrap());
        assert_eq!(content(&other).0, 1);
    }

    #[test]
    fn the_empty_database_is_the_one_that_sqlite_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA page_size=4096; PRAGMA journal_mode=WAL; PRAGMA journal_mode=DELETE;").unwrap();
        drop(conn);
        let mut written = fs::read(&path).unwrap();
        assert_eq!(written.len(), 4096);
        // It counts its changes and notes its own version there.
        for noted in [24..28, 92..100] {
            written[noted].fill(0);
        }
        assert_eq!(written, empty_database());
    }

    #[test]
    fn folders_that_change_places_and_back_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let (in_use, first, other) = locked_and_other(dir.path());
        let own = connect(&in_use.folder, USUAL).unwrap();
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
