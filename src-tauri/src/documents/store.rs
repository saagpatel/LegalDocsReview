//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! An upload is first copied to `<id>.part`. Its row is saved next, and only then does the file get
//! its real name. If the app stops in between, the next start knows by the row what to do: finish the
//! name, or remove a copy that never became a document.
//!
//! Only one copy of the app uses the folder at a time (see `only_one`), and in it the one database
//! connection is held from the look at a row until its file is in place, or gone.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{compute_file_hash, get_file_size};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::private_file;

const UNFINISHED: &str = "part";

pub fn unfinished_name(id: &str) -> String {
    format!("{id}.{UNFINISHED}")
}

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
    let aside = docs_dir.join(unfinished_name(id));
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
    let doc = documents::insert_as(&conn, id, &new)?;
    if let Err(e) = put_in_place(aside, &stored) {
        documents::delete(&conn, id)?;
        return Err(e.into());
    }
    Ok(doc)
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
    let stored = PathBuf::from(settled(conn, id)?.stored_path);
    let real = fs::canonicalize(&stored).ok();
    let shared = documents::other_stored_paths(conn, id)?.iter().map(Path::new).any(|other| {
        other == stored || (real.is_some() && fs::canonicalize(other).ok() == real)
    });
    // A document without a stored file has nothing to remove. For any other, a file that cannot be
    // looked at stops the delete, or it would come back with its disk.
    if !shared && !stored.as_os_str().is_empty() && !is_gone(&stored) {
        remove_file(&stored)?;
    }
    let tx = conn.unchecked_transaction()?;
    documents::delete(&tx, id)?;
    Ok(tx.commit()?)
}

/// Only true when somebody could look: a file in a folder that is a link to a disk that is not there
/// is out of reach, not gone. A folder that was never made, or is there no more, has nothing in it.
pub fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        && path.parent().is_some_and(|folder| fs::metadata(folder).is_ok() || is_gone(folder))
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

/// Tidies what an upload left behind when the app stopped. Called once, at the start.
pub fn finish_uploads(db: &Database, docs_dir: &Path) {
    let conn = db.conn.lock().expect("db lock poisoned");
    let Ok(entries) = fs::read_dir(docs_dir) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if path.extension().is_some_and(|e| e == UNFINISHED) && uuid::Uuid::parse_str(id).is_ok() {
            if let Err(e) = finish_upload(&conn, id, &path, docs_dir) {
                log::warn!("start-up: an unfinished copy was left as it is: {e}");
            }
        }
    }
}

/// The document, with its own file under its stored path. Whoever reads or removes a stored file asks
/// here: while the document's copy still has its unfinished name, something else can have the stored
/// one. When the upload cannot be finished, this fails, and nothing is read or removed. Only
/// `pages::ensure` does not ask: it compares the hash of the file before it reads its pages.
pub fn settled(conn: &Connection, id: &str) -> AppResult<Document> {
    let doc = documents::get_by_id(conn, id)?;
    let copy = Path::new(&doc.stored_path).with_file_name(unfinished_name(id));
    if !fs::exists(&copy)? {
        return Ok(doc);
    }
    finish_upload(conn, id, &copy, copy.parent().unwrap_or(Path::new("")))?;
    documents::get_by_id(conn, id)
}

fn finish_upload(conn: &Connection, id: &str, copy: &Path, docs_dir: &Path) -> AppResult<()> {
    let doc = match documents::get_by_id(conn, id) {
        Err(AppError::NotFound(_)) => return Ok(fs::remove_file(copy)?),
        doc => doc?,
    };
    let name = Path::new(&doc.stored_path).file_name().unwrap_or_default();
    let mut stored = docs_dir.join(name);
    if !is_free(&stored)? {
        // Something else has the name. It is not the document's, so the document goes elsewhere.
        stored = stored_path(docs_dir, &uuid::Uuid::new_v4().to_string());
    }
    documents::move_stored(conn, id, &stored.to_string_lossy())?;
    Ok(fs::rename(copy, &stored)?)
}

/// Nothing is there, or only the empty file that `put_in_place` takes a name with.
fn is_free(stored: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(stored) {
        Ok(meta) => Ok(meta.is_file() && meta.len() == 0),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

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

        finish_uploads(&app.db, &app.docs);

        assert_eq!(docs.each_ref().map(text), ["one", "two", "three"]);
        assert!(!lost.exists());
        assert_eq!(app.files().len(), 4, "{:?}", app.files());
    }

    #[test]
    fn a_document_whose_name_was_taken_gets_its_file_under_another() {
        let app = app();
        for foreign_is_a_folder in [false, true] {
            let doc = app.upload("a contract").unwrap();
            let foreign = PathBuf::from(&doc.stored_path);
            fs::rename(&foreign, app.docs.join(unfinished_name(&doc.id))).unwrap();
            if foreign_is_a_folder {
                fs::create_dir(&foreign).unwrap();
            } else {
                fs::write(&foreign, "something else").unwrap();
            }
            finish_uploads(&app.db, &app.docs);
            let conn = app.db.conn.lock().unwrap();
            let doc = documents::get_by_id(&conn, &doc.id).unwrap();
            assert_eq!(text(&doc), "a contract");
            delete(&conn, &doc.id).unwrap();
            assert!(!Path::new(&doc.stored_path).exists());
            assert!(foreign.is_dir() || fs::read_to_string(&foreign).unwrap() == "something else");
        }
        assert_eq!(app.files().len(), 2, "only what is not the app's: {:?}", app.files());
    }

    #[test]
    fn a_foreign_file_is_neither_read_nor_removed_while_the_document_waits_for_its_name() {
        use crate::commands::document_commands::extract_text_for;
        use crate::testsupport::pdfgen::build_pdf;
        let app = app();
        let pdf = |words: &str| build_pdf(&[vec![words.to_string()]]);
        let source = app.dir.path().join("Lease.pdf");
        fs::write(&source, pdf("a contract")).unwrap();
        let doc = upload(&app.db, &source, &app.docs, "lease".into()).unwrap();
        let foreign = Path::new(&doc.stored_path);
        fs::rename(foreign, app.docs.join(unfinished_name(&doc.id))).unwrap();
        fs::write(foreign, pdf("something else")).unwrap();
        let extract = || tauri::async_runtime::block_on(extract_text_for(&app.db, &doc.id));

        // The start cannot give the document another name, and neither can what comes after it.
        app.run("CREATE TRIGGER no BEFORE UPDATE OF stored_path ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;");
        finish_uploads(&app.db, &app.docs);
        assert!(extract().is_err());
        assert!(delete(&app.db.conn.lock().unwrap(), &doc.id).is_err());
        let still = documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(still.raw_text.is_none());
        assert_eq!(app.files().len(), 2, "both files are still there");

        app.run("DROP TRIGGER no;");
        assert_eq!(extract().unwrap().raw_text.as_deref(), Some("a contract"));
        delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert_eq!(fs::read(foreign).unwrap(), pdf("something else"));
        assert_eq!(app.files().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_document_stays_while_its_folder_is_on_a_disk_that_is_not_there() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let (disk, away) = (app.dir.path().join("disk"), app.dir.path().join("unplugged"));
        fs::rename(&app.docs, &disk).unwrap();
        std::os::unix::fs::symlink(&disk, &app.docs).unwrap();
        fs::rename(&disk, &away).unwrap();
        let conn = app.db.conn.lock().unwrap();
        assert!(delete(&conn, &doc.id).is_err());
        assert!(documents::get_by_id(&conn, &doc.id).is_ok());

        fs::rename(&away, &disk).unwrap();
        delete(&conn, &doc.id).unwrap();
        assert!(app.files().is_empty());
    }

    #[test]
    fn a_document_whose_file_is_gone_can_be_deleted() {
        let app = app();
        // The file alone is gone, the whole old home is gone, or there never was a file.
        for stored_path in [app.dir.path().join("a.pdf"), app.dir.path().join("old/home/a.pdf"), PathBuf::new()] {
            let doc = app.upload("a contract").unwrap();
            fs::remove_file(&doc.stored_path).unwrap();
            let conn = app.db.conn.lock().unwrap();
            documents::move_stored(&conn, &doc.id, &stored_path.to_string_lossy()).unwrap();
            delete(&conn, &doc.id).unwrap();
            assert!(documents::get_by_id(&conn, &doc.id).is_err(), "{stored_path:?}");
        }
    }

    /// One thread uploads, and others delete whatever is in the list, as fast as they can.
    #[test]
    fn uploads_and_deletes_at_the_same_time_leave_a_file_for_each_row_and_no_other() {
        let app = app();
        let source = app.source("a contract");
        let done = AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let all_worked = (0..60).all(|_| upload(&app.db, &source, &app.docs, "lease".into()).is_ok());
                done.store(true, Ordering::Relaxed);
                assert!(all_worked);
            });
            for _ in 0..2 {
                threads.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let conn = app.db.conn.lock().unwrap();
                        let Some(doc) = documents::list_all(&conn).unwrap().pop() else { continue };
                        assert!(Path::new(&doc.stored_path).exists(), "a row without its file");
                        delete(&conn, &doc.id).unwrap();
                    }
                });
            }
        });
        app.upload("the last one").unwrap();
        let rows = documents::list_all(&app.db.conn.lock().unwrap()).unwrap();
        let mut names: Vec<_> = rows.iter().map(|doc| format!("{}.pdf", doc.id)).collect();
        names.sort();
        assert_eq!(app.files(), names);
    }
}
