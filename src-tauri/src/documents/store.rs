//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! If the app is killed between writing the file and inserting the row, a file without a row stays.
//! Nothing looks for such a file at the start: a file without a row need not be the app's own.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{compute_file_hash, get_file_size};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::Database;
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
    let added = add(db, &id, source, &stored, contract_type);
    if added.is_err() {
        // Only the file this call created. A row that was saved keeps its file.
        let conn = db.conn.lock().expect("db lock poisoned");
        if matches!(documents::get_by_id(&conn, &id), Err(AppError::NotFound(_))) {
            let _ = fs::remove_file(&stored);
        }
    }
    added
}

/// Only the content is copied. Finder's lock on the original would make a copy that cannot be
/// deleted, and its permissions could let others read the copy.
fn copy_into(source: &Path, dest: &Path) -> AppResult<()> {
    let mut from = File::open(source)?;
    let mut to = private_file::create_new(dest)?;
    if let Err(e) = io::copy(&mut from, &mut to).and_then(|_| to.sync_all()) {
        drop(to);
        let _ = fs::remove_file(dest);
        return Err(e.into());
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
    documents::insert_as(&conn, id, &new)
}

/// Deletes a document and its stored file. Earlier versions kept one file for a contract that was
/// uploaded twice: it stays until the last of its documents goes. Paths and their canonical forms
/// count as one file; two hard links are two names and each belongs to its row.
/// Returns the stored path when that file was not there. The document is still deleted. If it cannot
/// be told whether another document has the same file, nothing is deleted.
pub fn delete(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    let stored_path = documents::get_by_id(conn, id)?.stored_path;
    let stored = PathBuf::from(&stored_path);
    let mut missing = None;
    if !stored_path.is_empty() {
        let mut shared = false;
        for other in documents::stored_paths_like(conn, id)? {
            shared = shared || same_file(Path::new(&other), &stored)?;
        }
        let there = if shared { fs::symlink_metadata(&stored).map(drop) } else { remove_file(&stored) };
        match there {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => missing = Some(stored_path),
            Err(e) => return Err(e.into()),
        }
    }
    let tx = conn.unchecked_transaction()?;
    documents::delete(&tx, id)?;
    tx.commit()?;
    Ok(missing)
}

fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    // A path that leads nowhere is not the file. One that cannot be followed might be.
    let real = |path: &Path| match fs::canonicalize(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    };
    if a == b {
        return Ok(true);
    }
    let (a, b) = (real(a)?, real(b)?);
    Ok(a.is_some() && a == b)
}

/// Removes a stored file. If that is refused, Finder's lock may be on it, because earlier versions
/// copied it along: then the lock is taken off and it is tried again.
fn remove_file(stored: &Path) -> io::Result<()> {
    match fs::remove_file(stored) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            take_lock_off(stored);
            fs::remove_file(stored)
        }
        other => other,
    }
}

/// Takes off only the lock a person can set in Finder, and leaves every other flag as it is. It works
/// on the opened file and never through a link: a file behind one is not the app's own. All names of
/// a file share its lock, so a file that has another name keeps it.
#[cfg(target_os = "macos")]
fn take_lock_off(stored: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let Ok(file) = File::options().read(true).custom_flags(flags).open(stored) else { return };
    let Ok(meta) = file.metadata() else { return };
    if meta.is_file() && meta.st_nlink() == 1 && meta.st_flags() & libc::UF_IMMUTABLE != 0 {
        // SAFETY: `file` stays open through the call, so its number stands for this file.
        unsafe { libc::fchflags(file.as_raw_fd(), meta.st_flags() & !libc::UF_IMMUTABLE) };
    }
}

#[cfg(not(target_os = "macos"))]
fn take_lock_off(_stored: &Path) {}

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
    fn every_upload_has_a_file_of_its_own() {
        let app = app();
        let docs = ["one", "one", "two"].map(|content| app.upload(content).unwrap());
        assert_eq!(docs.each_ref().map(text), ["one", "one", "two"]);
        assert_eq!(app.files().len(), 3);
        for doc in &docs {
            assert!(doc.stored_path.ends_with(&format!("{}.pdf", doc.id)));
        }
        delete(&app.db.conn.lock().unwrap(), &docs[0].id).unwrap();
        assert_eq!(app.files().len(), 2);
        assert_eq!(text(&docs[1]), "one");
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
            delete(&conn, &first.id).unwrap();
            assert_eq!(text(&second), "a contract");
            delete(&conn, &second.id).unwrap();
            assert!(!Path::new(&second.stored_path).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn two_hard_links_are_two_names_and_each_goes_with_its_row() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let first_path = app.docs.join("one.pdf");
        let second_path = app.docs.join("two.pdf");
        fs::write(&first_path, "a contract").unwrap();
        fs::hard_link(&first_path, &second_path).unwrap();
        let conn = app.db.conn.lock().unwrap();
        let first = old_row(&conn, &first_path.to_string_lossy());
        let second = old_row(&conn, &second_path.to_string_lossy());
        delete(&conn, &first.id).unwrap();
        assert!(!first_path.exists());
        assert_eq!(fs::read_to_string(&second_path).unwrap(), "a contract");
        delete(&conn, &second.id).unwrap();
        assert!(!second_path.exists());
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
    fn a_lock_from_finder_stops_neither_a_copy_nor_a_delete() {
        let app = app();
        let source = app.source("a contract");
        let _source_lock = Locked::new(&source);
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        fs::remove_file(&doc.stored_path).expect("the copy is not locked");
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        let _stored_lock = Locked::new(Path::new(&doc.stored_path));
        assert!(fs::remove_file(&doc.stored_path).is_err());
        delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(app.files().is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_locked_file_with_another_name_keeps_its_lock_and_its_document() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let other = app.dir.path().join("other.pdf");
        fs::hard_link(&doc.stored_path, &other).unwrap();
        let _lock = Locked::new(&other);
        let conn = app.db.conn.lock().unwrap();
        assert!(delete(&conn, &doc.id).is_err());
        assert!(documents::get_by_id(&conn, &doc.id).is_ok());
        assert!(fs::remove_file(&other).is_err(), "still locked");
        assert_eq!(text(&doc), "a contract");
    }

    /// The other document's path cannot be followed now, but it is the same file.
    #[cfg(unix)]
    #[test]
    fn a_file_that_another_document_may_share_is_not_deleted_on_a_guess() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let app = app();
        let closed = app.dir.path().join("closed");
        fs::create_dir_all(&app.docs).unwrap();
        fs::create_dir(&closed).unwrap();
        symlink(&app.docs, closed.join("link")).unwrap();
        let stored = app.docs.join("3f1c9ab0_Lease.pdf");
        fs::write(&stored, "a contract").unwrap();
        let conn = app.db.conn.lock().unwrap();
        let first = old_row(&conn, &stored.to_string_lossy());
        let second = old_row(&conn, &closed.join("link/3f1c9ab0_Lease.pdf").to_string_lossy());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let deleted = delete(&conn, &first.id);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(deleted.is_err());
        assert!(documents::get_by_id(&conn, &first.id).is_ok());
        assert_eq!(text(&second), "a contract");
        delete(&conn, &first.id).unwrap();
        assert_eq!(text(&second), "a contract");
    }

    #[test]
    fn a_missing_file_that_two_documents_share_is_said_both_times() {
        let app = app();
        let path = app.docs.join("3f1c9ab0_Lease.pdf").to_string_lossy().into_owned();
        let conn = app.db.conn.lock().unwrap();
        for doc in [old_row(&conn, &path), old_row(&conn, &path)] {
            assert_eq!(delete(&conn, &doc.id).unwrap().as_deref(), Some(path.as_str()));
        }
    }

    #[test]
    fn the_hash_and_size_are_those_of_the_copy() {
        let app = app();
        let source = app.source("first");
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        fs::write(&source, "changed since").unwrap();
        assert_eq!(text(&doc), "first");
        assert_eq!(doc.file_hash, compute_file_hash(Path::new(&doc.stored_path)).unwrap());
        assert_eq!(doc.file_size, 5);
    }

    #[test]
    fn an_upload_that_fails_leaves_neither_a_file_nor_a_row() {
        let app = app();
        let kept = app.upload("kept").unwrap();
        assert!(upload(&app.db, &app.dir.path().join("missing.pdf"), &app.docs, "lease".into()).is_err());
        assert!(upload(&app.db, app.dir.path(), &app.docs, "lease".into()).is_err());
        app.run("CREATE TRIGGER no BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;");
        assert!(app.upload("a contract").is_err());
        assert_eq!(app.files(), [format!("{}.pdf", kept.id)]);
    }

    #[test]
    fn a_missing_file_still_deletes_the_document_and_returns_the_path() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::remove_file(&doc.stored_path).unwrap();
        let missing = delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert_eq!(missing.as_deref(), Some(doc.stored_path.as_str()));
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
    fn a_file_that_cannot_be_removed_keeps_the_document() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let err = delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap_err();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(err, AppError::Io(_)), "{err}");
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_ok());
    }
}
