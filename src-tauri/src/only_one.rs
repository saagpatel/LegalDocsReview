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

const LOCK: &str = "in-use.lock";
pub const DATABASE: &str = "legal_docs_review.db";

/// The lock and the folder it is for. They are part of the open database, so nobody can have one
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
    Ok(Database::open(&app_data.join(DATABASE), lock(app_data)?)?)
}

/// The folder, the lock and the database are opened one after the other by their paths. If those led
/// to different places, the app would lock one folder, or delete in one, and use another.
pub fn moved() -> AppError {
    AppError::Validation("Its database or its lock is a link, or the data folder was moved while the app started.".into())
}

fn lock(app_data: &Path) -> Result<InUse, Refused> {
    let folder = DataFolder::open(app_data)?;
    let file = File::options().create(true).truncate(false).write(true).open(app_data.join(LOCK))?;
    if !folder.holds(LOCK, &file.metadata()?)? {
        return Err(moved().into());
    }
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

    /// The path leads to a copy while the database is opened, and back again before anybody looks.
    #[cfg(unix)]
    #[test]
    fn a_database_from_another_folder_is_noticed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, link] = ["first", "copy", "link"].map(|name| dir.path().join(name));
        for folder in [&first, &copy] {
            drop(open_new(folder));
        }
        let lead_to = |folder: &Path| {
            let _ = fs::remove_file(&link);
            symlink(folder, &link).unwrap();
        };
        lead_to(&first);
        let in_use = lock(&link).unwrap();
        lead_to(&copy);
        // Nothing is written there: at a start this status would be set back.
        let of_the_copy = || rusqlite::Connection::open(copy.join(DATABASE)).unwrap();
        of_the_copy().execute_batch("INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, processing_status)
            VALUES ('d', 'Lease.pdf', '', '', '', 1, 'lease', 'analyzing');").unwrap();
        let refused = Database::open(&link.join(DATABASE), in_use);
        lead_to(&first);
        assert!(refused.err().unwrap().to_string().contains("was moved"));
        let status: String = of_the_copy().query_row("SELECT processing_status FROM documents", [], |row| row.get(0)).unwrap();
        assert_eq!(status, "analyzing");
        drop(open(&link).unwrap());
        let folder = DataFolder::open(&first).unwrap();
        for (other, held) in [(&first, true), (&copy, false)] {
            assert_eq!(folder.holds(LOCK, &fs::metadata(other.join(LOCK)).unwrap()).unwrap(), held);
        }
        // A link in the folder itself would let two installations share one database or one lock.
        for name in [DATABASE, LOCK] {
            let away = first.join("away");
            fs::rename(first.join(name), &away).unwrap();
            symlink(copy.join(name), first.join(name)).unwrap();
            assert!(matches!(open(&first), Err(Refused::Failed(_))), "{name}");
            fs::rename(&away, first.join(name)).unwrap();
        }
        drop(open(&first).unwrap());
    }

    #[cfg(unix)]
    fn open_new(folder: &Path) -> Database {
        fs::create_dir(folder).unwrap();
        open(folder).unwrap()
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
