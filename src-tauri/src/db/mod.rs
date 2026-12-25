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

use rusqlite::{Connection, ErrorCode};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::data_folder::DataFolder;
use crate::error::{AppError, AppResult};
use crate::only_one::InUse;

const FILE: &str = "legal_docs_review.db";

/// Writes the database anew, without anything that was deleted. secure_delete alone is not enough: when
/// SQLite moves a row to another page, a copy can stay in the old one. To be called after the delete is
/// saved. Returns what the person has to know when that does not work.
pub fn wipe_deleted(conn: &Connection) -> Option<String> {
    let rewritten = conn.execute_batch("VACUUM");
    // Also after an error: most of the text goes with the log alone.
    let is_empty = empty_log(conn);
    let why = match rewritten.and(is_empty) {
        Ok(true) => return None,
        Err(e) if e.sqlite_error_code() != Some(ErrorCode::DatabaseBusy) => format!("cleaning up failed: {e}"),
        _ => "another program is using that".into(),
    };
    Some(format!("Its text may still be in the app's database for a while, because {why}."))
}

/// Writes the log into the database and empties it, because it can still hold text that is deleted or
/// replaced. Returns whether nobody was in the way, which is no error to SQLite.
fn empty_log(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| Ok(row.get::<_, i64>(0)? == 0))
}

pub struct Database {
    pub conn: Mutex<Connection>,
    /// The last field, so that the lock is let go after the database is closed. Only a test has none.
    in_use: Option<InUse>,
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

/// The path of the database as SQLite says it: without links, so it can lead out of the folder.
#[cfg(unix)]
fn path_of(conn: &Connection) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: the connection is open. SQLite's text ends in a zero byte and is copied at once.
    let path = unsafe {
        let path = rusqlite::ffi::sqlite3_db_filename(conn.handle(), c"main".as_ptr());
        if path.is_null() { return PathBuf::new() }
        std::ffi::CStr::from_ptr(path)
    };
    std::ffi::OsStr::from_bytes(path.to_bytes()).into()
}

#[cfg(not(unix))]
fn path_of(_conn: &Connection) -> PathBuf {
    PathBuf::new()
}

/// Whether the path still leads to the open folder, and SQLite has opened the database in it. It does
/// not notice another disk that is mounted there only for the moment of the opening, if the two files
/// have the same number, nor that the database is also that of another folder with a lock of its own.
pub fn is_in_place(folder: &DataFolder, conn: &Connection) -> AppResult<bool> {
    Ok(folder.is_in_place()? && folder.has(FILE, &path_of(conn))? && !has_moved(conn)?)
}

impl Database {
    /// There is no open database without the lock that keeps other copies of the app away.
    /// SQLite opens its files by their paths, and does not open all of them at once. So the app looks
    /// whether another folder is there by now: before SQLite makes a file, before its first statement, and
    /// when all of them are open.
    pub fn open(in_use: InUse) -> AppResult<Self> {
        Self::open_with(in_use, |path| Connection::open(path))
    }

    /// `open` is SQLite's opening. A test can exchange the folder there. After an error the database is
    /// closed before the lock is let go.
    fn open_with(in_use: InUse, open: impl FnOnce(&Path) -> rusqlite::Result<Connection>) -> AppResult<Self> {
        let moved = || AppError::Validation("The data folder was moved or changed while the app started. Please open the app again.".into());
        if !in_use.folder.is_in_place()? {
            return Err(moved());
        }
        // SQLite does not say that the folder is gone, only that it cannot open or write a file.
        let unless_moved = |error: AppError, is_in_place: AppResult<bool>| if is_in_place.unwrap_or(true) { error } else { moved() };
        let conn = match open(&in_use.folder.path.join(FILE)) {
            Ok(conn) => conn,
            Err(error) => return Err(unless_moved(error.into(), in_use.folder.is_in_place().map_err(AppError::from))),
        };
        if !is_in_place(&in_use.folder, &conn)? {
            return Err(moved());
        }
        let db = Self { conn: Mutex::new(conn), in_use: Some(in_use) };
        let started = db.start();
        let stays = is_in_place(db.folder(), &db.conn.lock().expect("db lock poisoned"));
        match started {
            Err(error) => Err(unless_moved(error, stays)),
            Ok(()) => if stays? { Ok(db) } else { Err(moved()) },
        }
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
        let db = Self { conn: Mutex::new(Connection::open(path)?), in_use: None };
        db.start()?;
        Ok(db)
    }

    fn start(&self) -> AppResult<()> {
        // secure_delete overwrites what is deleted or replaced. Without it, that text stays readable in
        // the database file until its space is used again.
        self.conn.lock().expect("db lock poisoned").execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")?;
        self.run_migrations()?;
        {
            let conn = self.conn.lock().expect("db lock poisoned");
            // Failing to tidy old statuses must not stop the app from starting.
            if let Err(e) = self::documents::reset_interrupted(&conn) {
                log::warn!("start-up: could not reset stopped analyses: {e}");
            }
            if let Err(e) = self::documents::drop_lost_comparisons(&conn) {
                log::warn!("start-up: could not remove comparisons with deleted documents: {e}");
            }
            // The app ends without closing the database, so the log of the last time is still there.
            if !matches!(empty_log(&conn), Ok(true)) {
                log::warn!("start-up: could not empty the log of the database");
            }
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::only_one;
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_exchanged_while_sqlite_opens_the_database_stops_the_start() {
        use std::fs::rename;
        let dir = tempfile::tempdir().unwrap();
        let [first, other, away] = ["first", "other", "away"].map(|name| dir.path().join(name));
        drop(only_one::open(&first).unwrap());
        drop(only_one::open(&other).unwrap());
        let status = |sql: &str| Connection::open(other.join(FILE)).unwrap().query_row(sql, [], |row| row.get::<_, String>(0)).unwrap();
        // An analysis under way is set back at every start, so it shows whether anybody has written there.
        let new = "INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, processing_status)
            VALUES ('d', 'Lease.pdf', '', '', '', 1, 'lease', 'analyzing') RETURNING processing_status";
        assert_eq!(status(new), "analyzing");
        let exchanged = Database::open_with(only_one::lock(&first).unwrap(), |path| {
            rename(&first, &away).and_then(|()| rename(&other, &first)).unwrap();
            Connection::open(path)
        });
        let refused = exchanged.err().map(|error| error.to_string()).unwrap_or_default();
        rename(&first, &other).unwrap();
        assert_eq!(status("SELECT processing_status FROM documents"), "analyzing");
        assert!(refused.contains("was moved"), "{refused}");
    }

    /// Another program holds the database, so SQLite waits with its first change until the link is turned.
    #[cfg(unix)]
    #[test]
    fn a_link_that_is_turned_after_the_opening_stops_the_start() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, link] = ["first", "copy", "link"].map(|name| dir.path().join(name));
        drop(only_one::open(&first).unwrap());
        drop(only_one::open(&copy).unwrap());
        symlink(&first, &link).unwrap();
        let other = Connection::open(first.join(FILE)).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (opened, is_open) = std::sync::mpsc::channel();
        let in_use = only_one::lock(&link).unwrap();
        let refused = std::thread::scope(|scope| {
            let start = scope.spawn(move || Database::open_with(in_use, |path| {
                let conn = Connection::open(path)?;
                conn.busy_timeout(Duration::from_secs(60))?;
                opened.send(()).unwrap();
                Ok(conn)
            }));
            is_open.recv().unwrap();
            // The look right after the opening takes less than that.
            std::thread::sleep(Duration::from_millis(300));
            assert!(!start.is_finished());
            std::fs::remove_file(&link).unwrap();
            symlink(&copy, &link).unwrap();
            other.execute_batch("COMMIT").unwrap();
            start.join().unwrap().err().map(|error| error.to_string()).unwrap_or_default()
        });
        assert!(refused.contains("was moved"), "{refused}");
    }

    #[cfg(unix)]
    #[test]
    fn a_database_that_cannot_be_opened_says_whether_the_folder_was_moved() {
        use std::fs::{rename, write};
        for (what, says) in [("nothing", "unable to open"), ("the folder", "was moved"), ("the one above", "was moved")] {
            let dir = tempfile::tempdir().unwrap();
            let [above, away] = ["above", "away"].map(|name| dir.path().join(name));
            let in_use = {
                drop(only_one::open(&above.join("data")).unwrap());
                only_one::lock(&above.join("data")).unwrap()
            };
            let opened = Database::open_with(in_use, |path| match what {
                "nothing" => Connection::open(path.join("no folder")),
                "the folder" => rename(above.join("data"), &away).map(|()| Connection::open(path)).unwrap(),
                _ => rename(&above, &away).and_then(|()| write(&above, "")).map(|()| Connection::open(path)).unwrap(),
            });
            let refused = opened.err().unwrap().to_string();
            assert!(refused.contains(says), "{what}: {refused}");
        }
    }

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

    fn delete(conn: &Connection, id: &str) -> Option<String> {
        documents::delete(conn, id).unwrap();
        wipe_deleted(conn)
    }

    #[test]
    fn the_text_of_a_deleted_document_or_template_is_in_no_file_of_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("app.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let [gone, _kept] = ["secret rent", "another rent"].map(|words| document(&conn, words));
        let template = templates::insert(&conn, "T", "lease", None, &text("secret standard")).unwrap();
        // First in the database file itself, so that deleting has to overwrite it there.
        assert!(empty_log(&conn).unwrap());
        for words in ["secret rent", "secret standard", "another rent"] {
            assert_eq!(files_with(dir.path(), words), ["app.db"], "{words}");
        }
        assert_eq!(delete(&conn, &gone), None);
        assert!(files_with(dir.path(), "secret rent").is_empty());
        assert_eq!(templates::delete_for_good(&conn, &template.id).unwrap(), None);
        assert!(files_with(dir.path(), "secret standard").is_empty());
        assert_eq!(files_with(dir.path(), "another rent"), ["app.db"]);
    }

    #[test]
    fn what_an_earlier_version_deleted_goes_with_the_next_delete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let [first, second] = ["secret rent", "another rent"].map(|words| document(&conn, words));
        conn.execute_batch("PRAGMA secure_delete=OFF;").unwrap();
        documents::delete(&conn, &first).unwrap();
        conn.execute_batch("PRAGMA secure_delete=ON;").unwrap();
        assert!(empty_log(&conn).unwrap());
        assert_eq!(files_with(dir.path(), "secret rent"), ["app.db"]);
        assert_eq!(delete(&conn, &second), None);
        assert!(files_with(dir.path(), "secret rent").is_empty());
    }

    #[test]
    fn replaced_text_is_gone_after_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Database::new(&path).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let id = document(&conn, "secret rent");
            assert!(empty_log(&conn).unwrap());
            pages::store_extraction(&conn, &id, &text("another rent"), Some(1), &[text("another rent")]).unwrap();
        }
        // The app ends without closing it.
        std::mem::forget(db);
        assert_eq!(files_with(dir.path(), "secret rent"), ["app.db"]);
        let _db = Database::new(&path).unwrap();
        assert!(files_with(dir.path(), "secret rent").is_empty());
        assert_eq!(files_with(dir.path(), "another rent"), ["app.db"]);
    }

    #[test]
    fn a_failure_that_is_nobody_elses_fault_says_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("app.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        conn.execute_batch("BEGIN").unwrap();
        let note = wipe_deleted(&conn).unwrap();
        assert!(note.contains("cleaning up failed: cannot VACUUM") && !note.contains("another program"), "{note}");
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
        let note = delete(&conn, &first).unwrap();
        assert!(note.contains("another program"), "{note}");
        assert!(documents::get_by_id(&conn, &first).is_err());
        assert!(!files_with(dir.path(), "secret rent").is_empty());
        other.execute_batch("COMMIT").unwrap();
        assert_eq!(delete(&conn, &second), None);
        assert!(files_with(dir.path(), "secret rent").is_empty());
    }
}
