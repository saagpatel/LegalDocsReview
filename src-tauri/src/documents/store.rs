//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! If the app is killed between writing the file and inserting the row, or between deleting the row
//! and removing the file, a file without a row stays.
//! Nothing looks for such a file at the start: a file without a row need not be the app's own.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{compute_file_hash, get_file_size};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::{empty_log, Database};
use crate::error::{AppError, AppResult};
use crate::private_file;

fn stored_path(docs_dir: &Path, id: &str) -> PathBuf {
    docs_dir.join(format!("{id}.pdf"))
}

/// Copies a file into the app's folder and adds it as a document.
pub fn upload(db: &Database, source: &Path, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    fs::create_dir_all(docs_dir)?;
    let id = uuid::Uuid::new_v4().to_string();
    let stored = stored_path(docs_dir, &id);
    copy_into(source, &stored)?;
    add(db, &id, source, &stored, contract_type).map_err(|error| undo(&stored, error))
}

/// Removes the copy that this upload made, and says so if that fails: no document leads to it.
fn undo(copy: &Path, error: AppError) -> AppError {
    match fs::remove_file(copy) {
        Ok(()) => error,
        Err(left) => AppError::Validation(format!("{error}. The copy of the contract could not be removed: {} ({left})", copy.display())),
    }
}

/// Only the content is copied. Finder's lock on the original would make a copy that cannot be
/// deleted, and its permissions could let others read the copy.
fn copy_into(source: &Path, dest: &Path) -> AppResult<()> {
    // Opening a pipe would wait for somebody who writes, and a device may never end.
    let not_a_file = || AppError::Validation("This is not a file that can be uploaded.".into());
    if !fs::metadata(source)?.is_file() {
        return Err(not_a_file());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let mut from = options.open(source)?;
    if !from.metadata()?.is_file() {
        return Err(not_a_file());
    }
    let mut to = private_file::create_new(dest)?;
    if let Err(e) = io::copy(&mut from, &mut to).and_then(|_| to.sync_all()) {
        drop(to);
        return Err(undo(dest, e.into()));
    }
    Ok(())
}

/// Hash and size are those of the finished copy, because the original can change at any time.
fn add(db: &Database, id: &str, source: &Path, stored: &Path, contract_type: String) -> AppResult<Document> {
    let new = CreateDocument {
        filename: source.file_name().map_or("unknown.pdf".into(), |n| n.to_string_lossy().to_string()),
        original_path: source.to_string_lossy().to_string(),
        stored_path: stored.to_string_lossy().to_string(),
        file_hash: compute_file_hash(stored)?,
        file_size: get_file_size(stored)?,
        contract_type,
    };
    let conn = db.conn.lock().expect("db lock poisoned");
    // Saved and read back as one: after an error there is no row, and the file can go.
    let tx = conn.unchecked_transaction()?;
    let saved = documents::insert_as(&tx, id, &new)?;
    tx.commit()?;
    Ok(saved)
}

/// The stored file of a document that is deleted already, and those of all others at that moment.
pub struct Leftover {
    stored: String,
    others: Vec<String>,
}

/// Deletes a document. Its row is gone for good before anybody touches its file, so no error and no
/// crash can leave a document without its file.
pub fn forget(conn: &Connection, id: &str) -> AppResult<Leftover> {
    let stored = documents::get_by_id(conn, id)?.stored_path;
    let tx = conn.unchecked_transaction()?;
    let others = documents::other_stored_paths(&tx, id)?;
    documents::delete(&tx, id)?;
    tx.commit()?;
    empty_log(conn);
    Ok(Leftover { stored, others })
}

impl Leftover {
    /// Removes the file, unless another document may need it. Returns a sentence for the person when it
    /// was not there or is still there. It can wait for a slow disk, so do not hold the database here.
    pub fn clean_up(self) -> Option<String> {
        if self.stored.is_empty() {
            return None;
        }
        remove_unless_used(&self.stored, &self.others)
            .unwrap_or_else(|error| Some(format!("Its file could not be removed ({error}). It is still there: {}", self.stored)))
    }
}

/// Earlier versions kept one file for a contract that was uploaded twice, and a person may have put
/// links into the folder. So as long as another document reaches the same file, however it does,
/// nothing on the disk is touched. The same if nobody can tell now where another one leads. The app
/// stores plain files only, so it removes nothing else: a way to other files may lead through a link.
fn remove_unless_used(path: &str, others: &[String]) -> io::Result<Option<String>> {
    let stored = Path::new(path);
    let entry = match fs::symlink_metadata(stored) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Some(format!("Its file was not found: {path}. If it is on a disk that is not connected, it is still there.")));
        }
        entry => entry?,
    };
    let file = which_file(stored)?;
    let mut unsure = None;
    for other in others.iter().filter(|other| !other.is_empty()) {
        match which_file(Path::new(other)) {
            Ok(Some(same)) if Some(&same) == file.as_ref() => return Ok(Some("Its file was kept, because another document uses it.".into())),
            Ok(Some(_)) => {}
            _ if is_gone(Path::new(other), stored) => {}
            _ => unsure = Some(other),
        }
    }
    if !entry.is_file() {
        return Ok(Some(format!("Only the document was removed, because there is a link or a folder in place of its file: {path}")));
    }
    if let Some(other) = unsure {
        return Ok(Some(format!("Its file was kept: {path}. Another document may need it, because the file of that one cannot be reached now: {other}")));
    }
    match remove_file(stored) {
        // Another delete that ran at the same time was faster.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        removed => removed?,
    }
    Ok((names_of(&entry) > 1).then(|| format!("Its file is still there under another name. Only this one was removed: {path}")))
}

/// Whether another document plainly has no file: nothing is at its path, not even a link that leads
/// nowhere, and it would be in the very folder of the file that is deleted. Of any other folder nobody
/// knows whether it is the right one: a disk that is away can leave an empty one in its place.
fn is_gone(other: &Path, stored: &Path) -> bool {
    let nothing = fs::symlink_metadata(other).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let folder = |path: &Path| path.parent().and_then(|folder| which_file(folder).ok().flatten());
    nothing && folder(other).is_some_and(|other| Some(other) == folder(stored))
}

/// What stands for a file, whatever path leads to it.
#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

/// The file that a path leads to in the end, or `None` when it leads nowhere.
fn which_file(path: &Path) -> io::Result<Option<FileId>> {
    #[cfg(unix)]
    let found = fs::metadata(path).map(|meta| {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    });
    #[cfg(not(unix))]
    let found = fs::canonicalize(path);
    match found {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        found => found.map(Some),
    }
}

/// How many names a file has.
#[cfg(unix)]
fn names_of(entry: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(entry)
}

/// On Windows, Rust does not tell yet. A second name that a person made there is not noticed.
#[cfg(not(unix))]
fn names_of(_entry: &fs::Metadata) -> u64 {
    1
}

/// Removes a stored file. If that is refused, Finder's lock may be on it, because earlier versions
/// copied it along: then the lock is taken off and it is tried again.
fn remove_file(stored: &Path) -> io::Result<()> {
    match fs::remove_file(stored) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            let put_back = take_lock_off(stored);
            fs::remove_file(stored).inspect_err(|_| {
                if let Some(put_back) = put_back {
                    put_back();
                }
            })
        }
        other => other,
    }
}

/// Takes off only the lock a person can set in Finder, and leaves every other flag as it is. It works
/// on the opened file and never through a link: a file behind one is not the app's own. All names of
/// a file share its lock, so a file that has another name keeps it. Gives what puts the lock back.
#[cfg(target_os = "macos")]
fn take_lock_off(stored: &Path) -> Option<impl FnOnce()> {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let Ok(file) = File::options().read(true).custom_flags(flags).open(stored) else { return None };
    let Ok(meta) = file.metadata() else { return None };
    let locked = meta.is_file() && meta.st_nlink() == 1 && meta.st_flags() & libc::UF_IMMUTABLE != 0;
    let set = move |file: &File, flags: u32| {
        // SAFETY: `file` stays open through the call, so its number stands for this file.
        unsafe { libc::fchflags(file.as_raw_fd(), flags) };
    };
    if !locked {
        return None;
    }
    set(&file, meta.st_flags() & !libc::UF_IMMUTABLE);
    Some(move || set(&file, meta.st_flags()))
}

#[cfg(not(target_os = "macos"))]
fn take_lock_off(_stored: &Path) -> Option<fn()> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct App {
        dir: tempfile::TempDir,
        docs: PathBuf,
        db: Database,
    }

    fn app() -> App {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("documents");
        App { docs, db: Database::in_memory().unwrap(), dir }
    }

    impl App {
        fn source(&self, content: &str) -> PathBuf {
            let source = self.dir.path().join("Lease.pdf");
            fs::write(&source, content).unwrap();
            source
        }

        fn upload(&self, content: &str) -> AppResult<Document> {
            upload(&self.db, &self.source(content), &self.docs, "lease".into())
        }

        fn files(&self) -> Vec<String> {
            let name = |e: io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
            let mut names: Vec<_> = fs::read_dir(&self.docs).map(|d| d.map(name).collect()).unwrap_or_default();
            names.sort();
            names
        }

        fn run(&self, sql: &str) {
            self.db.conn.lock().unwrap().execute_batch(sql).unwrap();
        }
    }

    fn text(doc: &Document) -> String {
        fs::read_to_string(&doc.stored_path).unwrap()
    }

    #[test]
    fn every_upload_has_a_file_of_its_own() {
        let app = app();
        let docs = ["one", "one", "two"].map(|content| app.upload(content).unwrap());
        assert_eq!(docs.each_ref().map(text), ["one", "one", "two"]);
        assert_eq!(app.files().len(), 3);
        for doc in &docs {
            assert!(doc.stored_path.ends_with(&format!("{}.pdf", doc.id)));
        }
        fs::remove_file(&docs[0].stored_path).unwrap();
        assert_eq!(text(&docs[1]), "one");
    }

    #[test]
    fn a_file_that_is_there_already_is_never_replaced() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let taken = app.docs.join("taken.pdf");
        fs::write(&taken, "old").unwrap();
        assert!(private_file::create_new(&taken).is_err());
        assert_eq!(fs::read_to_string(&taken).unwrap(), "old");
        assert!(copy_into(&app.source("new"), &taken).is_err());
        assert_eq!(fs::read_to_string(&taken).unwrap(), "old");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_a_copy() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let source = app.source("a contract");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        assert_eq!(fs::metadata(&doc.stored_path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    /// Sets Finder's lock, and takes it off at the end so that the temporary folder can go.
    #[cfg(target_os = "macos")]
    struct Locked(std::ffi::CString);

    #[cfg(target_os = "macos")]
    impl Locked {
        fn new(path: &Path) -> Self {
            let path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            // SAFETY: `path` ends in a zero byte and lives through the call, which only reads it.
            assert_eq!(unsafe { libc::chflags(path.as_ptr(), libc::UF_IMMUTABLE) }, 0);
            Self(path)
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Locked {
        fn drop(&mut self) {
            // SAFETY: as above. A file that is gone gives an error, and that is fine.
            unsafe { libc::chflags(self.0.as_ptr(), 0) };
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lock_from_finder_does_not_come_along() {
        let app = app();
        let source = app.source("a contract");
        let _lock = Locked::new(&source);
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        fs::remove_file(&doc.stored_path).expect("the copy is not locked");
    }

    #[test]
    fn the_hash_and_size_are_those_of_the_copy() {
        let app = app();
        let source = app.source("first");
        fs::create_dir_all(&app.docs).unwrap();
        let stored = stored_path(&app.docs, "one");
        copy_into(&source, &stored).unwrap();
        fs::write(&source, "changed since").unwrap();
        let doc = add(&app.db, "one", &source, &stored, "lease".into()).unwrap();
        assert_eq!(text(&doc), "first");
        assert_eq!(doc.file_hash, compute_file_hash(&stored).unwrap());
        assert_eq!(doc.file_size, 5);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_or_a_device_is_refused_at_once() {
        let app = app();
        let pipe = app.dir.path().join("pipe.pdf");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: `name` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        for source in [pipe.as_path(), Path::new("/dev/zero")] {
            let refused = upload(&app.db, source, &app.docs, "lease".into());
            assert!(matches!(refused, Err(AppError::Validation(_))), "{refused:?}");
        }
        assert!(app.files().is_empty());
    }

    #[test]
    fn an_upload_that_fails_leaves_neither_a_file_nor_a_row() {
        let app = app();
        let kept = app.upload("kept").unwrap();
        assert!(upload(&app.db, &app.dir.path().join("missing.pdf"), &app.docs, "lease".into()).is_err());
        assert!(upload(&app.db, app.dir.path(), &app.docs, "lease".into()).is_err());
        for (breaks, mended) in [
            ("CREATE TRIGGER no BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;", "DROP TRIGGER no;"),
            // The row is saved but cannot be read back.
            ("CREATE TRIGGER no AFTER INSERT ON documents BEGIN DELETE FROM documents WHERE id = NEW.id; END;", "DROP TRIGGER no;"),
            ("ALTER TABLE documents RENAME TO away;", "ALTER TABLE away RENAME TO documents;"),
        ] {
            app.run(breaks);
            assert!(app.upload("a contract").is_err(), "{breaks}");
            app.run(mended);
            assert_eq!(app.files(), [format!("{}.pdf", kept.id)], "{breaks}");
            let rows: i64 = app.db.conn.lock().unwrap().query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0)).unwrap();
            assert_eq!(rows, 1, "{breaks}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_cannot_be_removed_after_an_error_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let stored = Path::new(&doc.stored_path);
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let error = undo(stored, AppError::Validation("no".into())).to_string();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(error.contains(&doc.stored_path), "{error}");
    }

    fn delete(conn: &Connection, id: &str) -> AppResult<Option<String>> {
        Ok(forget(conn, id)?.clean_up())
    }

    const KEPT: Option<&str> = Some("Its file was kept, because another document uses it.");

    fn old_row(conn: &Connection, stored_path: &str) -> Document {
        documents::insert(conn, &CreateDocument {
            filename: "Lease.pdf".into(),
            original_path: "/elsewhere/Lease.pdf".into(),
            stored_path: stored_path.into(),
            file_hash: "3f1c9ab0".into(),
            file_size: 10,
            contract_type: "lease".into(),
        }).unwrap()
    }

    #[test]
    fn a_file_that_two_old_uploads_share_stays_until_the_last_one_is_deleted() {
        let app = app();
        fs::create_dir_all(app.docs.join("sub")).unwrap();
        for other_path in ["3f1c9ab0_Lease.pdf", "sub/../3f1c9ab0_Lease.pdf"] {
            fs::write(app.docs.join("3f1c9ab0_Lease.pdf"), "a contract").unwrap();
            let conn = app.db.conn.lock().unwrap();
            let first_path = app.docs.join("3f1c9ab0_Lease.pdf").to_string_lossy().into_owned();
            let second_path = app.docs.join(other_path).to_string_lossy().into_owned();
            let first = old_row(&conn, &first_path);
            let second = old_row(&conn, &second_path);
            assert_eq!(delete(&conn, &first.id).unwrap().as_deref(), KEPT);
            assert_eq!(text(&second), "a contract");
            delete(&conn, &second.id).unwrap();
            assert!(!Path::new(&second.stored_path).exists());
        }
    }

    /// Whatever leads to the file, and in whichever order the documents go: none loses its file, and
    /// the app never says just "deleted" while the contract is still there.
    #[cfg(unix)]
    #[test]
    fn no_link_or_second_name_makes_a_document_lose_its_file_or_hides_what_is_left() {
        use std::os::unix::fs::symlink;
        for way in ["a second name", "a link", "a link to a link"] {
            for file_goes_first in [true, false] {
                let app = app();
                fs::create_dir_all(&app.docs).unwrap();
                let (file, other) = (app.docs.join("3f1c9ab0_Lease.pdf"), app.docs.join("other.pdf"));
                fs::write(&file, "a contract").unwrap();
                let rows = [&file, &other].map(|path| old_row(&app.db.conn.lock().unwrap(), &path.to_string_lossy()));
                match way {
                    "a second name" => fs::hard_link(&file, &other).unwrap(),
                    "a link to a link" => {
                        symlink(&file, app.docs.join("between.pdf")).unwrap();
                        symlink(app.docs.join("between.pdf"), &other).unwrap();
                    }
                    _ => symlink(&file, &other).unwrap(),
                }
                let conn = app.db.conn.lock().unwrap();
                let [first, last] = if file_goes_first { [&rows[0], &rows[1]] } else { [&rows[1], &rows[0]] };
                assert_eq!(delete(&conn, &first.id).unwrap().as_deref(), KEPT, "{way}");
                assert_eq!(text(last), "a contract", "{way}");
                let note = delete(&conn, &last.id).unwrap();
                let left = file.exists();
                assert_eq!(note.is_some(), left || other.exists(), "{way}, {file_goes_first}: {note:?}");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_locked_file_with_another_name_keeps_its_lock() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let other = app.dir.path().join("other.pdf");
        fs::hard_link(&doc.stored_path, &other).unwrap();
        let _lock = Locked::new(&other);
        let conn = app.db.conn.lock().unwrap();
        assert!(delete(&conn, &doc.id).unwrap().unwrap().contains(&format!("still there: {}", doc.stored_path)));
        assert!(fs::remove_file(&other).is_err(), "still locked");
        assert_eq!(text(&doc), "a contract");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_locked_file_that_cannot_be_removed_stays_locked() {
        use std::os::macos::fs::MetadataExt;
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let _lock = Locked::new(Path::new(&doc.stored_path));
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let deleted = delete(&app.db.conn.lock().unwrap(), &doc.id);
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(deleted.unwrap().unwrap().contains("could not be removed"));
        assert_ne!(fs::metadata(&doc.stored_path).unwrap().st_flags() & libc::UF_IMMUTABLE, 0);
    }

    #[test]
    fn a_missing_file_that_two_documents_share_is_said_both_times() {
        let app = app();
        let path = app.docs.join("3f1c9ab0_Lease.pdf").to_string_lossy().into_owned();
        let conn = app.db.conn.lock().unwrap();
        for doc in [old_row(&conn, &path), old_row(&conn, &path)] {
            assert!(delete(&conn, &doc.id).unwrap().unwrap().contains(&path));
        }
    }

    /// The folder under another path, and, where the drive takes it, the name in another spelling.
    #[cfg(unix)]
    #[test]
    fn another_path_to_the_same_file_keeps_it_until_the_last_document_goes() {
        let app = app();
        fs::create_dir_all(&app.docs).unwrap();
        let alias = app.dir.path().join("alias");
        std::os::unix::fs::symlink(&app.docs, &alias).unwrap();
        for other in [alias.join("3f1c9ab0_Lease.pdf"), app.docs.join("3f1c9ab0_lease.pdf")] {
            let stored = app.docs.join("3f1c9ab0_Lease.pdf");
            fs::write(&stored, "a contract").unwrap();
            if !other.exists() {
                return; // This drive tells capitals apart.
            }
            let conn = app.db.conn.lock().unwrap();
            let first = old_row(&conn, &stored.to_string_lossy());
            let second = old_row(&conn, &other.to_string_lossy());
            assert_eq!(delete(&conn, &first.id).unwrap().as_deref(), KEPT);
            assert_eq!(text(&second), "a contract");
            assert_eq!(delete(&conn, &second.id).unwrap(), None);
            assert!(app.files().is_empty());
        }
    }

    /// Another document may be reached through a link that stands in place of a file.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_no_file_to_remove() {
        let app = app();
        let folder = app.dir.path().join("folder");
        fs::create_dir_all(&app.docs).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("lease.pdf"), "a contract").unwrap();
        let link = app.docs.join("old.pdf");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        let conn = app.db.conn.lock().unwrap();
        let old = old_row(&conn, &link.to_string_lossy());
        let current = old_row(&conn, &link.join("lease.pdf").to_string_lossy());
        assert!(delete(&conn, &old.id).unwrap().unwrap().contains("Only the document was removed"));
        assert_eq!(text(&current), "a contract");
    }

    #[test]
    fn a_missing_file_still_deletes_the_document_and_is_said() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::remove_file(&doc.stored_path).unwrap();
        let missing = delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(missing.unwrap().contains(&format!("not found: {}", doc.stored_path)));
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_err());
    }

    #[test]
    fn an_empty_stored_path_is_deleted_with_no_missing_file() {
        let app = app();
        let conn = app.db.conn.lock().unwrap();
        let doc = old_row(&conn, "");
        assert_eq!(delete(&conn, &doc.id).unwrap(), None);
        assert!(documents::get_by_id(&conn, &doc.id).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_removed_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let note = delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(note.contains("could not be removed") && note.contains(&doc.stored_path), "{note}");
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_err());
        assert_eq!(text(&doc), "a contract");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lock_from_finder_does_not_stop_a_delete() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let _lock = Locked::new(Path::new(&doc.stored_path));
        assert!(fs::remove_file(&doc.stored_path).is_err());
        delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(app.files().is_empty());
    }

    /// The way of the other document to the file is closed, or its disk is away.
    #[cfg(unix)]
    #[test]
    fn a_file_is_kept_while_nobody_can_tell_where_another_document_leads() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        for way in ["away", "away, with an empty folder in its place", "closed"] {
            let app = app();
            let disk = app.dir.path().join("disk");
            fs::create_dir_all(&app.docs).unwrap();
            fs::create_dir(&disk).unwrap();
            let stored = app.docs.join("3f1c9ab0_Lease.pdf");
            fs::write(&stored, "a contract").unwrap();
            symlink(&stored, disk.join("link.pdf")).unwrap();
            let conn = app.db.conn.lock().unwrap();
            let first = old_row(&conn, &stored.to_string_lossy());
            let second = old_row(&conn, &disk.join("link.pdf").to_string_lossy());
            // Uploaded as another contract, and replaced by a link since.
            conn.execute("UPDATE documents SET file_hash = 'other' WHERE id = ?1", [&second.id]).unwrap();
            let elsewhere = app.dir.path().join("elsewhere");
            let set = |mode| fs::set_permissions(&disk, fs::Permissions::from_mode(mode)).unwrap();
            match way {
                "closed" => set(0o000),
                _ => fs::rename(&disk, &elsewhere).unwrap(),
            }
            if way.contains("empty folder") {
                fs::create_dir(&disk).unwrap();
            }
            let note = delete(&conn, &first.id);
            match way {
                "closed" => set(0o755),
                _ => fs::rename(&elsewhere, &disk).unwrap(),
            }
            let note = note.unwrap().unwrap();
            assert!(note.contains("was kept") && note.contains(&second.stored_path), "{way}: {note}");
            assert_eq!(text(&second), "a contract", "{way}");
            let left = delete(&conn, &second.id).unwrap().unwrap();
            assert!(left.contains("in place of its file") && stored.exists(), "{way}: {left}");
        }
    }

    /// Refused at once, and only when everything is written for good.
    #[test]
    fn a_row_that_cannot_be_deleted_keeps_its_file() {
        for (breaks, mended) in [
            ("CREATE TRIGGER no BEFORE DELETE ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;", "DROP TRIGGER no;"),
            (
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE late (id TEXT REFERENCES documents(id) DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER no AFTER DELETE ON documents BEGIN INSERT INTO late VALUES ('nobody'); END;",
                "DROP TRIGGER no; DROP TABLE late;",
            ),
        ] {
            let app = app();
            let doc = app.upload("a contract").unwrap();
            app.run(breaks);
            assert!(delete(&app.db.conn.lock().unwrap(), &doc.id).is_err(), "{breaks}");
            app.run(mended);
            assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_ok());
            assert_eq!(text(&doc), "a contract");
            assert_eq!(delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap(), None);
            assert!(app.files().is_empty());
        }
    }

    /// One lost file must not make every other contract stay on the disk.
    #[test]
    fn a_lost_file_of_another_document_keeps_nothing() {
        let app = app();
        old_row(&app.db.conn.lock().unwrap(), "");
        let lost = app.upload("a contract").unwrap();
        fs::remove_file(&lost.stored_path).unwrap();
        let doc = app.upload("a contract").unwrap();
        assert_eq!(delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap(), None);
        assert!(app.files().is_empty());
    }
}
