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

/// The file that is locked.
const LOCK: &str = "in-use.lock";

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
    let mut folder = DataFolder::open(app_data)?;
    let file = folder.open_or_create(LOCK)?;
    // A copy that was just closed can take a moment to end.
    for _ in 0..10 {
        match file.try_lock() {
            Ok(()) => {
                folder.is_locked_by(LOCK, &file)?;
                return Ok(InUse { _lock: file, folder });
            }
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

    /// So that a group can share the folder.
    #[cfg(unix)]
    #[test]
    fn a_new_lock_has_the_rights_of_any_new_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("usual"), "").unwrap();
        drop(open(dir.path()).unwrap());
        let [new, usual] = [LOCK, "usual"].map(|name| fs::metadata(dir.path().join(name)).unwrap().permissions().mode());
        assert_eq!(new, usual);
    }

    /// Two installations, the second one with an analysis under way.
    #[cfg(unix)]
    fn two_installations(dir: &Path) -> [PathBuf; 2] {
        let [first, copy] = ["first", "copy"].map(|name| dir.join(name));
        for folder in [&first, &copy] {
            drop(open(folder).unwrap());
        }
        // Set back at every start, so it shows whether anybody has written there.
        in_folder(&copy).execute_batch(A_DOCUMENT).unwrap();
        [first, copy]
    }

    const A_DOCUMENT: &str = "INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, processing_status)
        VALUES ('d', 'Lease.pdf', '', '', '', 1, 'lease', 'analyzing');";

    #[cfg(unix)]
    fn in_folder(folder: &Path) -> rusqlite::Connection {
        rusqlite::Connection::open(folder.join("legal_docs_review.db")).unwrap()
    }

    fn status(db: &rusqlite::Connection) -> String {
        db.query_row("SELECT processing_status FROM documents", [], |row| row.get(0)).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_was_moved_or_replaced_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let [first, copy] = two_installations(dir.path());
        let away = dir.path().join("away");
        let was_moved = |in_use| Database::open(in_use).err().unwrap().to_string().contains("was moved");
        let files = |folder: &Path| fs::read_dir(folder).unwrap().count();
        let in_use = lock(&first).unwrap();
        fs::rename(&first, &away).unwrap();
        assert!(was_moved(in_use));
        assert!(!first.exists());
        let in_use = lock(&away).unwrap();
        fs::rename(&away, &first).unwrap();
        fs::create_dir(&away).unwrap();
        assert!(was_moved(in_use));
        assert_eq!(files(&away), 0);
        fs::remove_dir(&away).unwrap();
        let in_use = lock(&first).unwrap();
        fs::rename(&first, &away).unwrap();
        fs::rename(&copy, &first).unwrap();
        let before = files(&first);
        assert!(was_moved(in_use));
        assert_eq!((files(&first), status(&in_folder(&first)).as_str()), (before, "analyzing"));
    }

    /// The link leads to another installation, or follows the folder, and an empty one is in its old place.
    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_elsewhere_after_the_lock_stops_the_start() {
        for follows in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy] = two_installations(dir.path());
            let [link, away] = ["link", "away"].map(|name| dir.path().join(name));
            symlink(&first, &link).unwrap();
            let in_use = lock(&link).unwrap();
            fs::remove_file(&link).unwrap();
            if follows {
                fs::rename(&first, &away).unwrap();
                fs::create_dir(&first).unwrap();
                symlink(&away, &link).unwrap();
            } else {
                symlink(&copy, &link).unwrap();
            }
            assert!(Database::open(in_use).err().unwrap().to_string().contains("was moved"), "{follows}");
            assert_eq!(fs::read_dir(&first).unwrap().count() == 0, follows);
            assert_eq!(status(&in_folder(&copy)), "analyzing");
        }
    }

    /// Another copy of the app would lock the new file, and both would run.
    #[cfg(unix)]
    #[test]
    fn a_lock_that_was_removed_or_exchanged_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LOCK);
        for is_exchanged in [false, true] {
            let in_use = lock(dir.path()).unwrap();
            fs::remove_file(&path).unwrap();
            if is_exchanged {
                fs::write(&path, "").unwrap();
            }
            assert!(Database::open(in_use).err().unwrap().to_string().contains("was moved"), "{is_exchanged}");
            assert!(!has_database(dir.path()));
        }
    }

    /// Each time SQLite opens the database while another folder is there.
    #[cfg(unix)]
    #[test]
    fn a_database_that_sqlite_did_not_open_in_the_locked_folder_is_noticed() {
        for (by_link, is_back) in [(false, true), (true, true), (false, false)] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy] = two_installations(dir.path());
            let [own, other] = [&first, &copy].map(|folder| folder.join("legal_docs_review.db"));
            let away = dir.path().join("away");
            let folder = DataFolder::open(&first).unwrap();
            assert!(crate::db::is_in_place(&folder, &in_folder(&first)).unwrap());
            if by_link {
                let linked = dir.path().join("linked");
                fs::create_dir(&linked).unwrap();
                symlink(&other, linked.join("legal_docs_review.db")).unwrap();
                fs::rename(&first, &away).unwrap();
                fs::rename(&linked, &first).unwrap();
            } else {
                if !is_back {
                    // The very same database, in a folder with a lock of its own.
                    fs::remove_file(&other).unwrap();
                    fs::hard_link(&own, &other).unwrap();
                }
                fs::rename(&first, &away).unwrap();
                fs::rename(&copy, &first).unwrap();
            }
            let wrong = in_folder(&first);
            if is_back {
                fs::rename(&first, dir.path().join("gone")).unwrap();
                fs::rename(&away, &first).unwrap();
            }
            if by_link {
                assert!(other.exists());
            }
            assert!(!crate::db::is_in_place(&folder, &wrong).unwrap(), "by link: {by_link}, back: {is_back}");
        }
    }

    #[test]
    fn a_first_start_a_second_one_and_one_with_a_log_from_a_kill_find_their_documents() {
        let dir = tempfile::tempdir().unwrap();
        let [first, killed] = ["first", "killed"].map(|name| dir.path().join(name));
        let db = open(&first).unwrap();
        db.conn.lock().unwrap().execute_batch(A_DOCUMENT).unwrap();
        // As a kill leaves it: the document is only in the log.
        fs::create_dir(&killed).unwrap();
        for name in ["legal_docs_review.db", "legal_docs_review.db-wal"] {
            fs::copy(first.join(name), killed.join(name)).unwrap();
        }
        drop(db);
        for folder in [first, killed] {
            assert_eq!(status(&open(&folder).unwrap().conn.lock().unwrap()), "extracted");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_may_not_be_listed_and_a_lock_that_may_not_be_read_are_enough() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let rights = |mode| fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
        drop(open(dir.path()).unwrap());
        fs::set_permissions(dir.path().join(LOCK), fs::Permissions::from_mode(0o200)).unwrap();
        rights(0o300);
        let opened = open(dir.path()).map(drop);
        rights(0o700);
        opened.unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (own, target) = (dir.path().join(LOCK), dir.path().join("nothing there"));
        symlink(&target, own).unwrap();
        let refused = open(dir.path()).err().unwrap().to_string();
        assert!(refused.contains("in-use.lock is a link"), "{refused}");
        assert!(!target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_the_lock_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::{ffi::OsStringExt, fs::OpenOptionsExt};
        let pipe = std::ffi::CString::new(dir.path().join(LOCK).into_os_string().into_vec()).unwrap();
        // SAFETY: `pipe` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let (done, ended) = std::sync::mpsc::channel();
        let folder = dir.path().to_path_buf();
        thread::spawn(move || done.send(matches!(open(&folder), Err(Refused::Failed(_)))));
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)), Ok(true));
        // Also when somebody reads there, and before anybody tries to lock it, which some systems refuse
        // for a pipe and others do not.
        let _reader = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(dir.path().join(LOCK)).unwrap();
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
