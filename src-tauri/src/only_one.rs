//! One copy of the app at a time works in the data folder.
//!
//! The app holds a lock on a file there as long as it runs, and takes it before it opens the
//! database. The system lets go of the lock when the process ends, also after a crash.
//! An older version of the app does not know the lock and can still run beside this one.

use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::Path;
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::data_folder::DataFolder;
use crate::db::Database;
use crate::error::AppError;

/// The lock and the folder it is in. They are part of the open database, so nobody can have one
/// without the other.
#[derive(Debug)]
pub struct InUse {
    _lock: File,
    pub folder: DataFolder,
}

/// Why this copy of the app does not start. The words are for the person.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("LegalDocs is already open. Please use the window that is open.")]
    AlreadyOpen,
    #[error("LegalDocs could not open its data, so it did not start.\n\n{0}")]
    Failed(AppError),
}

impl<E: Into<AppError>> From<E> for Refused {
    fn from(e: E) -> Self {
        Self::Failed(e.into())
    }
}

/// Opens the database, but only as the one copy of the app that uses this folder. Without the lock,
/// whatever the reason, nothing in the folder is opened.
pub fn open(app_data: &Path) -> Result<Database, Refused> {
    fs::create_dir_all(app_data)?;
    Ok(Database::open(lock(app_data)?)?)
}

pub(crate) fn lock(app_data: &Path) -> Result<InUse, Refused> {
    let folder = DataFolder::open(app_data)?;
    let file = folder.open_or_create("in-use.lock")?;
    // A copy that was just closed can take a moment to end.
    for _ in 0..10 {
        match file.try_lock() {
            Ok(()) => return Ok(InUse { _lock: file, folder }),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(100)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Err(Refused::AlreadyOpen)
}

/// The words of a refusal, kept until the app can show them.
struct NotStarted(String);

/// Keeps a refusal for [`say_if_refused`]. The message is not shown while the app is still being set
/// up. The words go to the terminal first, in case no message can be shown.
pub fn remember(app: &AppHandle, refused: &Refused) {
    let _ = writeln!(std::io::stderr(), "{refused}");
    app.manage(NotStarted(refused.to_string()));
}

/// Shows why the app does not start, and ends it. Showing does not hold up the app's events, so a
/// person can also quit it.
pub fn say_if_refused(app: &AppHandle) {
    let Some(refused) = app.try_state::<NotStarted>() else { return };
    let end = EndsTheApp(app.clone());
    let message = app.dialog().message(&refused.0).title("LegalDocs").kind(MessageDialogKind::Warning);
    message.show(move |_| drop(end));
}

/// Ends the app when it is dropped: after the message was read, and also when it could not be shown.
/// There is no window, so nobody could end the app otherwise.
struct EndsTheApp(AppHandle);

impl Drop for EndsTheApp {
    fn drop(&mut self) {
        self.0.exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(unix)]
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    const FOLDER: &str = "LEGAL_DOCS_TEST_FOLDER";

    fn has_database(folder: &Path) -> bool {
        folder.join("legal_docs_review.db").exists()
    }

    #[test]
    fn a_second_copy_is_refused_before_it_opens_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let first = lock(dir.path()).unwrap();
        assert!(matches!(open(dir.path()), Err(Refused::AlreadyOpen)));
        assert!(!has_database(dir.path()));
        drop(first);
        // The open database holds the lock, whatever else is dropped.
        let first = open(dir.path()).unwrap();
        assert!(has_database(dir.path()));
        assert!(matches!(open(dir.path()), Err(Refused::AlreadyOpen)));
        drop(first);
        open(dir.path()).unwrap();
    }

    #[test]
    fn a_lock_that_cannot_be_taken_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        // A folder in place of the file cannot be opened for writing.
        fs::create_dir(dir.path().join("in-use.lock")).unwrap();
        assert!(matches!(open(dir.path()), Err(Refused::Failed(_))));
        assert!(!has_database(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_folder_is_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, link) = (dir.path().join("data"), dir.path().join("link"));
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        // The disk it leads to is not there.
        assert!(matches!(open(&link), Err(Refused::Failed(_))));
        fs::create_dir(&folder).unwrap();
        let _first = open(&link).unwrap();
        assert!(matches!(open(&folder), Err(Refused::AlreadyOpen)));
    }

    /// Two installations, the second one with an analysis under way, and a link to the first.
    #[cfg(unix)]
    fn first_copy_and_link(dir: &Path) -> [PathBuf; 3] {
        let [first, copy, link] = ["first", "copy", "link"].map(|name| dir.join(name));
        for folder in [&first, &copy] {
            drop(open(folder).unwrap());
        }
        // Set back at every start, so it shows whether anybody has written there.
        in_folder(&copy).execute_batch("INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, processing_status)
            VALUES ('d', 'Lease.pdf', '', '', '', 1, 'lease', 'analyzing');").unwrap();
        symlink(&first, &link).unwrap();
        [first, copy, link]
    }

    #[cfg(unix)]
    fn in_folder(folder: &Path) -> rusqlite::Connection {
        rusqlite::Connection::open(folder.join("legal_docs_review.db")).unwrap()
    }

    #[cfg(unix)]
    fn is_untouched(copy: &Path) -> bool {
        in_folder(copy).query_row("SELECT processing_status FROM documents", [], |row| row.get::<_, String>(0)).unwrap() == "analyzing"
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_to_a_copy_later_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, link] = first_copy_and_link(dir.path());
        let in_use = lock(&link).unwrap();
        fs::remove_file(&link).unwrap();
        symlink(&copy, &link).unwrap();
        let db = Database::open(in_use).unwrap();
        assert_eq!(db.folder().path, fs::canonicalize(&first).unwrap());
        assert!(is_untouched(&copy));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_takes_the_place_of_the_locked_one_is_noticed_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, _] = first_copy_and_link(dir.path());
        let in_use = lock(&first).unwrap();
        fs::rename(&first, dir.path().join("away")).unwrap();
        fs::rename(&copy, &first).unwrap();
        let files = || fs::read_dir(&first).unwrap().count();
        let before = files();
        assert!(Database::open(in_use).err().unwrap().to_string().contains("was moved"));
        assert_eq!(files(), before, "SQLite has made its log there");
        assert!(is_untouched(&first));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_database_or_the_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, _] = first_copy_and_link(dir.path());
        for name in ["legal_docs_review.db", "in-use.lock"] {
            let (own, away) = (first.join(name), dir.path().join("away"));
            fs::rename(&own, &away).unwrap();
            for target in [copy.join(name), dir.path().join("nothing there")] {
                let is_there = target.exists();
                symlink(&target, &own).unwrap();
                let refused = open(&first).err().unwrap().to_string();
                assert!(refused.contains(&format!("{name} is a link")), "{refused}");
                assert_eq!(target.exists(), is_there, "{name}");
                fs::remove_file(&own).unwrap();
            }
            fs::rename(&away, &own).unwrap();
        }
        assert!(is_untouched(&copy));
        open(&first).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_the_lock_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = std::ffi::CString::new(dir.path().join("in-use.lock").to_str().unwrap()).unwrap();
        // SAFETY: `pipe` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let (done, ended) = std::sync::mpsc::channel();
        let folder = dir.path().to_path_buf();
        thread::spawn(move || done.send(matches!(open(&folder), Err(Refused::Failed(_)))));
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)), Ok(true));
        // Before anybody tries to lock it, which some systems refuse for a pipe and others do not.
        let error = DataFolder::open(dir.path()).unwrap().open_or_create("in-use.lock").unwrap_err();
        assert!(error.to_string().contains("not a file"), "{error}");
        assert!(!has_database(dir.path()));
    }

    /// The disks of a Mac take no such name.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_whose_name_is_not_utf_8_opens() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(std::ffi::OsStr::from_bytes(b"data \xff"));
        fs::create_dir(&folder).unwrap();
        symlink(&folder, dir.path().join("link")).unwrap();
        drop(open(&dir.path().join("link")).unwrap());
        assert!(has_database(&folder));
    }

    #[test]
    #[ignore = "not a test: a copy of the app that another test kills"]
    fn an_app_that_is_open() {
        if let Some(folder) = std::env::var_os(FOLDER) {
            let _open = open(Path::new(&folder)).unwrap();
            println!("it is open now");
            thread::sleep(Duration::from_secs(60));
        }
    }

    #[test]
    fn the_folder_is_free_again_when_the_app_was_killed() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Command::new(std::env::current_exe().unwrap())
            .args(["only_one::tests::an_app_that_is_open", "--exact", "--ignored", "--nocapture"])
            .env(FOLDER, dir.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = String::new();
        let mut out = app.stdout.take().unwrap();
        let mut byte = [0];
        while !said.contains("it is open now") && out.read(&mut byte).unwrap() == 1 {
            said.push(byte[0].into());
        }
        let refused = matches!(open(dir.path()), Err(Refused::AlreadyOpen));
        app.kill().unwrap();
        app.wait().unwrap();
        assert!(refused, "{said}");
        open(dir.path()).unwrap();
    }
}
