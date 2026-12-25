//! One copy of the app at a time works in the data folder.
//!
//! The app holds a lock on a file there as long as it runs, and takes it before it opens the
//! database. The system lets go of the lock when the process ends, also after a crash.

use std::fs::{self, File, TryLockError};
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::db::Database;
use crate::error::AppError;

/// The app keeps this as long as it runs.
#[derive(Debug)]
pub struct InUse(#[allow(dead_code)] File);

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
pub fn open(app_data: &Path) -> Result<(InUse, Database), Refused> {
    fs::create_dir_all(app_data)?;
    let in_use = lock(app_data)?;
    let database = Database::new(&app_data.join("legal_docs_review.db"))?;
    Ok((in_use, database))
}

fn lock(app_data: &Path) -> Result<InUse, Refused> {
    let file = File::options().create(true).truncate(false).write(true).open(app_data.join("in-use.lock"))?;
    // A copy that was just closed can take a moment to end.
    for _ in 0..10 {
        match file.try_lock() {
            Ok(()) => return Ok(InUse(file)),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(100)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Err(Refused::AlreadyOpen)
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
