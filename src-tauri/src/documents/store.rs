//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! An upload is first copied to `<id>.part`. Its row is saved next, and only then does the file get
//! its real name. If the app stops in between, the next start knows by the row what to do: finish the
//! name, or remove a copy that never became a document.

use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction};

use super::{compute_file_hash, get_file_size};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::private_file;

const UNFINISHED: &str = "part";

fn stored_path(docs_dir: &Path, id: &str) -> PathBuf {
    docs_dir.join(format!("{id}.pdf"))
}

/// Copies a file into the app's folder and adds it as a document.
pub fn upload(db: &Database, source: &Path, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    let id = uuid::Uuid::new_v4().to_string();
    fs::create_dir_all(docs_dir)?;
    let aside = copy_aside(source, docs_dir, &id)?;
    let added = add(db, &id, source, &aside, docs_dir, contract_type);
    if added.is_err() {
        // A row that could not be taken back needs its copy: the next start puts it in place.
        let conn = db.conn.lock().expect("db lock poisoned");
        if matches!(documents::get_by_id(&conn, &id), Err(AppError::NotFound(_))) {
            let _ = fs::remove_file(&aside);
        }
    }
    added
}

/// Only the content is copied. Finder's lock on the original would make a copy that cannot be
/// renamed or deleted, and its permissions could let others read the copy.
fn copy_aside(source: &Path, docs_dir: &Path, id: &str) -> io::Result<PathBuf> {
    let mut from = File::open(source)?;
    let aside = docs_dir.join(format!("{id}.{UNFINISHED}"));
    let mut to = private_file::create_new(&aside)?;
    if let Err(e) = io::copy(&mut from, &mut to).and_then(|_| to.sync_all()) {
        drop(to);
        let _ = fs::remove_file(&aside);
        return Err(e);
    }
    Ok(aside)
}

/// Hash and size are those of the finished copy, because the original can change at any time.
fn add(db: &Database, id: &str, source: &Path, aside: &Path, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    let stored = stored_path(docs_dir, id);
    let new = CreateDocument {
        filename: source.file_name().map_or("unknown.pdf".into(), |n| n.to_string_lossy().to_string()),
        original_path: source.to_string_lossy().to_string(),
        stored_path: stored.to_string_lossy().to_string(),
        file_hash: compute_file_hash(aside)?,
        file_size: get_file_size(aside)?,
        contract_type,
    };
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::insert_as(&conn, id, &new)?;
    if let Err(e) = put_in_place(aside, &stored) {
        documents::delete(&conn, id)?;
        return Err(e.into());
    }
    still_wanted(&conn, id, &stored)
}

/// Another instance of the app may have deleted the document before its file had this name.
fn still_wanted(conn: &Connection, id: &str, stored: &Path) -> AppResult<Document> {
    documents::get_by_id(conn, id).inspect_err(|e| {
        if matches!(e, AppError::NotFound(_)) {
            let _ = fs::remove_file(stored);
        }
    })
}

/// Gives a copy its name. The name is taken with an empty file first, which fails when something is
/// there already, so the rename can only replace that empty file.
fn put_in_place(aside: &Path, stored: &Path) -> io::Result<()> {
    private_file::create_new(stored)?;
    fs::rename(aside, stored).inspect_err(|_| {
        let _ = fs::remove_file(stored);
    })
}

/// Deletes a document and its stored file. Earlier versions kept one file for a contract that was
/// uploaded twice: it stays until the last of its documents goes. The disk decides what is one file,
/// because on a Mac `Lease.pdf` and `lease.pdf` are.
pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    let stored = delete_undecided(&tx, id)?;
    tx.commit()?;
    // An upload in another instance sees the row until the commit, and can have put its file in place.
    remove_if_there(stored.as_deref())
}

/// Gives the stored file, unless another document uses it.
fn delete_undecided(tx: &Transaction, id: &str) -> AppResult<Option<PathBuf>> {
    let stored = PathBuf::from(documents::get_by_id(tx, id)?.stored_path);
    let real = fs::canonicalize(&stored).ok();
    let shared = documents::other_stored_paths(tx, id)?.iter().map(Path::new).any(|other| {
        other == stored || (real.is_some() && fs::canonicalize(other).ok() == real)
    });
    let stored = (!shared).then_some(stored);
    remove_if_there(stored.as_deref())?;
    documents::delete(tx, id)?;
    Ok(stored)
}

fn remove_if_there(stored: Option<&Path>) -> AppResult<()> {
    match stored {
        Some(stored) if stored.exists() => Ok(remove_file(stored)?),
        _ => Ok(()),
    }
}

/// Removes a stored file. If that is refused, Finder's lock may be on it, because earlier versions
/// copied it along: then the lock is taken off and it is tried again.
pub fn remove_file(stored: &Path) -> io::Result<()> {
    match fs::remove_file(stored) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            take_lock_off(stored);
            fs::remove_file(stored)
        }
        other => other,
    }
}

/// Takes off only the lock a person can set in Finder, and leaves every other flag as it is. It works
/// on the opened file and never through a link: a file behind one is not the app's own.
#[cfg(target_os = "macos")]
fn take_lock_off(stored: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let Ok(file) = File::options().read(true).custom_flags(flags).open(stored) else { return };
    let Ok(meta) = file.metadata() else { return };
    if meta.is_file() && meta.st_flags() & libc::UF_IMMUTABLE != 0 {
        // SAFETY: `file` stays open through the call, so its number stands for this file.
        unsafe { libc::fchflags(file.as_raw_fd(), meta.st_flags() & !libc::UF_IMMUTABLE) };
    }
}

#[cfg(not(target_os = "macos"))]
fn take_lock_off(_stored: &Path) {}

/// Held as long as the app runs, so that another start knows it is not alone.
pub struct InUse(#[allow(dead_code)] File);

/// Tidies what an upload left behind when the app stopped, but only when no other instance of the app
/// uses this folder: a copy that looks unfinished could be one it is making right now.
pub fn start(db: &Database, app_data: &Path, docs_dir: &Path) -> Option<InUse> {
    let lock = || -> io::Result<File> {
        let file = File::options().create(true).truncate(false).write(true).open(app_data.join("in-use.lock"))?;
        // Alone for the tidying, then shared with later instances. Every instance holds its share, so
        // the first one can end without the next start taking the others' copies for leftovers.
        match file.try_lock() {
            Ok(()) => {
                finish_uploads(&db.conn.lock().expect("db lock poisoned"), docs_dir);
                file.unlock()?;
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
        file.lock_shared()?;
        Ok(file)
    };
    lock().map(InUse).inspect_err(|e| log::warn!("start-up: the data folder could not be locked: {e}")).ok()
}

fn finish_uploads(conn: &Connection, docs_dir: &Path) {
    let Ok(entries) = fs::read_dir(docs_dir) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if path.extension().is_none_or(|e| e != UNFINISHED) || uuid::Uuid::parse_str(id).is_err() {
            continue;
        }
        let stored = stored_path(docs_dir, id);
        let done = match documents::get_by_id(conn, id) {
            Ok(_) if is_free(&stored) => fs::rename(&path, &stored),
            // It can be the only copy of a document that is still there.
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(AppError::NotFound(_)) => fs::remove_file(&path),
            Err(_) => continue,
        };
        if let Err(e) = done {
            log::warn!("start-up: an unfinished copy was left as it is: {e}");
        }
    }
}

/// Nothing is there, or only the empty file that `put_in_place` takes a name with.
fn is_free(stored: &Path) -> bool {
    match fs::symlink_metadata(stored) {
        Ok(meta) => meta.is_file() && meta.len() == 0,
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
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
            let mut names: Vec<_> = fs::read_dir(&self.docs).unwrap().map(name).collect();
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
            assert_eq!(doc.filename, "Lease.pdf");
        }
        // Deleting one leaves the same contract of the other alone.
        delete(&app.db.conn.lock().unwrap(), &docs[0].id).unwrap();
        assert_eq!(app.files().len(), 2);
        assert_eq!(text(&docs[1]), "one");
    }

    #[test]
    fn a_file_that_two_old_uploads_share_stays_until_the_last_one_is_deleted() {
        let app = app();
        fs::create_dir_all(app.docs.join("sub")).unwrap();
        // The second time the same file is reached by another path, as `lease.pdf` is on a Mac.
        for other_path in ["3f1c9ab0_Lease.pdf", "sub/../3f1c9ab0_Lease.pdf"] {
            fs::write(app.docs.join("3f1c9ab0_Lease.pdf"), "a contract").unwrap();
            let conn = app.db.conn.lock().unwrap();
            let [first, second] = ["3f1c9ab0_Lease.pdf", other_path].map(|name| {
                let new = CreateDocument {
                    filename: "Lease.pdf".into(),
                    original_path: "/elsewhere/Lease.pdf".into(),
                    stored_path: app.docs.join(name).to_string_lossy().to_string(),
                    file_hash: "3f1c9ab0".into(),
                    file_size: 10,
                    contract_type: "lease".into(),
                };
                documents::insert(&conn, &new).unwrap()
            });
            delete(&conn, &first.id).unwrap();
            assert_eq!(text(&second), "a contract");
            delete(&conn, &second.id).unwrap();
            assert!(!Path::new(&second.stored_path).exists());
        }
    }

    #[test]
    fn a_file_that_is_there_already_is_never_replaced() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let aside = copy_aside(&app.source("new"), &app.docs, "x").unwrap();
        let taken = app.docs.join("taken.pdf");
        fs::write(&taken, "old").unwrap();
        assert_eq!(put_in_place(&aside, &taken).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&taken).unwrap(), "old");
        assert!(copy_aside(&app.source("newer"), &app.docs, "x").is_err());
        assert_eq!(fs::read_to_string(&aside).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_a_copy_also_while_it_is_made() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let source = app.source("a contract");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
        // Looked at as it is created, before anything is written.
        let empty = app.docs.join("empty");
        private_file::create_new(&empty).unwrap();
        assert_eq!(mode(&empty), 0o600);
        assert_eq!(mode(&copy_aside(&source, &app.docs, "x").unwrap()), 0o600);
        assert_eq!(mode(Path::new(&app.upload("a contract").unwrap().stored_path)), 0o600);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lock_from_finder_stops_neither_a_copy_nor_a_delete() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let path = std::ffi::CString::new(doc.stored_path.as_str()).unwrap();
        // SAFETY: `path` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::chflags(path.as_ptr(), libc::UF_IMMUTABLE) }, 0);
        assert!(fs::remove_file(&doc.stored_path).is_err());
        let aside = copy_aside(Path::new(&doc.stored_path), &app.docs, "x").unwrap();
        fs::remove_file(aside).expect("the copy is not locked");
        delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(app.files().is_empty());
    }

    #[test]
    fn the_hash_is_that_of_the_copy_when_the_original_changes() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let aside = copy_aside(&app.source("first"), &app.docs, &id).unwrap();
        let source = app.source("changed since");
        let doc = add(&app.db, &id, &source, &aside, &app.docs, "lease".into()).unwrap();
        assert_eq!(text(&doc), "first");
        assert_eq!(doc.file_hash, compute_file_hash(Path::new(&doc.stored_path)).unwrap());
        assert_eq!(doc.file_size, 5);
    }

    #[test]
    fn an_upload_that_fails_leaves_neither_a_file_nor_a_row() {
        let app = app();
        assert!(upload(&app.db, &app.dir.path().join("missing.pdf"), &app.docs, "lease".into()).is_err());
        // A folder can be opened, but not copied.
        assert!(upload(&app.db, app.dir.path(), &app.docs, "lease".into()).is_err());
        assert!(app.files().is_empty());
        app.run("CREATE TRIGGER no BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;");
        assert!(app.upload("a contract").is_err());
        assert!(app.files().is_empty());
        assert!(documents::list_all(&app.db.conn.lock().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn a_document_whose_file_cannot_get_its_name_is_not_added() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let aside = copy_aside(&app.source("new"), &app.docs, "x").unwrap();
        fs::write(app.docs.join("x.pdf"), "old").unwrap();
        assert!(add(&app.db, "x", Path::new("Lease.pdf"), &aside, &app.docs, "lease".into()).is_err());
        assert!(documents::list_all(&app.db.conn.lock().unwrap()).unwrap().is_empty());
        assert_eq!(fs::read_to_string(app.docs.join("x.pdf")).unwrap(), "old");
    }

    #[test]
    fn a_document_deleted_before_its_file_was_in_place_leaves_no_file() {
        let app = app();
        let [gone, kept] = ["one", "two"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        documents::delete(&conn, &gone.id).unwrap();
        assert!(still_wanted(&conn, &gone.id, Path::new(&gone.stored_path)).is_err());
        assert!(still_wanted(&conn, &kept.id, Path::new(&kept.stored_path)).is_ok());
        assert_eq!(app.files(), [format!("{}.pdf", kept.id)]);
    }

    #[test]
    fn a_file_put_in_place_while_another_instance_deletes_its_document_goes_too() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let path = app.dir.path().join("test.db");
        let (uploader, deleter) = (Database::new(&path).unwrap(), Database::new(&path).unwrap());
        let (uploader, deleter) = (uploader.conn.lock().unwrap(), deleter.conn.lock().unwrap());
        let aside = copy_aside(&app.source("a contract"), &app.docs, "x").unwrap();
        let stored = stored_path(&app.docs, "x");
        let new = CreateDocument {
            filename: "Lease.pdf".into(),
            original_path: "/elsewhere/Lease.pdf".into(),
            stored_path: stored.to_string_lossy().to_string(),
            file_hash: "h".into(),
            file_size: 10,
            contract_type: "lease".into(),
        };
        documents::insert_as(&uploader, "x", &new).unwrap();

        let tx = deleter.unchecked_transaction().unwrap();
        let to_remove = delete_undecided(&tx, "x").unwrap();
        // The delete is not decided yet, so the upload still sees its row and keeps the file.
        put_in_place(&aside, &stored).unwrap();
        assert!(still_wanted(&uploader, "x", &stored).is_ok() && stored.exists());
        tx.commit().unwrap();
        remove_if_there(to_remove.as_deref()).unwrap();
        assert!(app.files().is_empty());
    }

    #[test]
    fn the_next_start_finishes_or_removes_what_an_upload_left() {
        let app = app();
        let docs = ["one", "two", "three"].map(|content| app.upload(content).unwrap());
        let part = |id: &str| app.docs.join(format!("{id}.part"));
        // The app stopped after the row was saved: before the name was taken, and just after.
        fs::rename(&docs[0].stored_path, part(&docs[0].id)).unwrap();
        fs::rename(&docs[1].stored_path, part(&docs[1].id)).unwrap();
        fs::write(&docs[1].stored_path, "").unwrap();
        // A copy without a row never became a document.
        let lost = part("6f0d1e6c-0f5e-4a39-9d43-0d2c3a6f7b11");
        fs::write(&lost, "half a con").unwrap();
        fs::write(part("a name somebody chose"), "not ours").unwrap();

        start(&app.db, app.dir.path(), &app.docs).unwrap();

        assert_eq!(docs.each_ref().map(text), ["one", "two", "three"]);
        assert!(!lost.exists());
        assert_eq!(app.files().len(), 4, "{:?}", app.files());
    }

    #[test]
    fn a_copy_whose_document_is_there_is_never_removed() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let part = app.docs.join(format!("{}.part", doc.id));
        fs::rename(&doc.stored_path, &part).unwrap();
        // Something else has the name: a folder, then a file with content.
        fs::create_dir(&doc.stored_path).unwrap();
        start(&app.db, app.dir.path(), &app.docs).unwrap();
        assert_eq!(fs::read_to_string(&part).unwrap(), "a contract");
        fs::remove_dir(&doc.stored_path).unwrap();
        fs::write(&doc.stored_path, "something else").unwrap();
        start(&app.db, app.dir.path(), &app.docs).unwrap();
        assert_eq!(fs::read_to_string(&part).unwrap(), "a contract");
        // Once the name is free, the document gets its file.
        fs::remove_file(&doc.stored_path).unwrap();
        start(&app.db, app.dir.path(), &app.docs).unwrap();
        assert_eq!(text(&doc), "a contract");
    }

    #[test]
    fn a_start_beside_another_instance_leaves_its_copies_alone() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let start = || start(&app.db, app.dir.path(), &app.docs).unwrap();
        let first = start();
        let id = uuid::Uuid::new_v4().to_string();
        let copying = copy_aside(&app.source("a contract"), &app.docs, &id).unwrap();
        let second = start();
        assert!(copying.exists());
        // The first one ends. The second still copies, so a third is not alone either.
        drop(first);
        let third = start();
        assert!(copying.exists());
        drop((second, third));
        start();
        assert!(!copying.exists());
    }
}
