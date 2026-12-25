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
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{compute_file_hash, get_file_size};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};
use crate::private_file;

const UNFINISHED: &str = "part";

/// A small file in the documents folder with a number that the database knows too, so that the app can
/// tell its folder from an empty one that stands in its place while a disk is away.
const MARK: &str = ".legaldocs-folder";
const MARK_SETTING: &str = "documents_folder";

pub fn unfinished_name(id: &str) -> String {
    format!("{id}.{UNFINISHED}")
}

fn stored_path(docs_dir: &Path, id: &str) -> PathBuf {
    docs_dir.join(format!("{id}.pdf"))
}

/// Copies a file into the app's folder and adds it as a document.
pub fn upload(db: &Database, source: &Path, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    let id = uuid::Uuid::new_v4().to_string();
    know_folder(&db.conn.lock().expect("db lock poisoned"), docs_dir, is_gone(docs_dir))?;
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
    documents::insert_as(&conn, id, &new)?;
    if let Err(e) = put_in_place(&conn, id, aside, stored) {
        documents::delete(&conn, id)?;
        return Err(e);
    }
    documents::get_by_id(&conn, id)
}

/// Gives a copy its name. If something else has it, the document goes elsewhere: the row says so first,
/// so that the app can stop at any point.
fn put_in_place(conn: &Connection, id: &str, copy: &Path, mut stored: PathBuf) -> AppResult<()> {
    let folder = stored.parent().unwrap_or(Path::new("")).to_path_buf();
    loop {
        documents::move_stored(conn, id, &stored.to_string_lossy())?;
        match rename_new(copy, &stored) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                stored = stored_path(&folder, &uuid::Uuid::new_v4().to_string());
            }
            done => return Ok(done?),
        }
    }
}

/// Renames a file, but never over something that is there, whatever it is and whenever it came.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c_path = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
        let (old, new) = (c_path(from)?, c_path(to)?);
        // SAFETY: both paths end in a zero byte and live through the call, which only reads them.
        #[cfg(target_os = "macos")]
        let failed = unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_EXCL) };
        // SAFETY: as above.
        #[cfg(target_os = "linux")]
        let failed = unsafe {
            libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE)
        };
        if failed == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        // Some drives cannot do this.
        if !matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)) {
            return Err(e);
        }
    }
    link_new(from, to)
}

/// The same in two steps. A second name for a file is only given when the name is free. If the app
/// stops in between, both names lead to the finished copy, and the next start takes the first away.
fn link_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from).inspect_err(|_| drop(fs::remove_file(to)))
}

/// Deletes a document and its stored file. Earlier versions kept one file for a contract that was
/// uploaded twice: it stays until the last of its documents goes. The disk decides what is one file,
/// because on a Mac `Lease.pdf` and `lease.pdf` are.
pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    let stored = PathBuf::from(settled(conn, id)?.stored_path);
    let shared = documents::other_stored_paths(conn, id)?.iter().map(Path::new).any(|other| {
        other == stored || is_one_file(other, &stored)
    });
    // A document without a stored file has nothing to remove. For any other, a file that cannot be
    // looked at stops the delete, or it would come back with its disk.
    if !shared && !stored.as_os_str().is_empty() {
        if !is_gone(&stored) {
            remove_file(&stored)?;
        } else if !is_known(conn, &stored) {
            return Err(AppError::Validation(format!(
                "The document was kept. Its file is not there, and the app cannot tell whether this is its folder. \
                 If it is on a disk, please connect it: {}",
                stored.display()
            )));
        }
    }
    let tx = conn.unchecked_transaction()?;
    documents::delete(&tx, id)?;
    Ok(tx.commit()?)
}

fn is_one_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    let number = |path: &Path| {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
    };
    #[cfg(not(unix))]
    let number = |path: &Path| fs::canonicalize(path).ok();
    number(a).is_some_and(|a| number(b) == Some(a))
}

/// Only true when somebody could look: a file in a folder that is a link to a disk that is not there
/// is out of reach, not gone. A folder that was never made, or is there no more, has nothing in it.
pub fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        && path.parent().is_some_and(|folder| fs::metadata(folder).is_ok() || is_gone(folder))
}

/// True when a missing file is really missing: its folder is the one the app knows, or there is none.
pub fn is_known(conn: &Connection, missing: &Path) -> bool {
    let Some(folder) = missing.parent() else { return false };
    let mark = read_mark(folder);
    is_gone(folder) || (mark.is_some() && mark == settings::get(conn, MARK_SETTING).ok().flatten())
}

/// Nothing for a mark that is not whole.
fn read_mark(folder: &Path) -> Option<String> {
    fs::read_to_string(folder.join(MARK)).ok().filter(|mark| uuid::Uuid::parse_str(mark).is_ok())
}

/// Puts the mark into the documents folder, and makes the folder when it `is_new`. Another folder is only
/// taken for the app's own when the list is empty, or when it has a damaged mark or a file from before
/// there were marks. An empty folder in place of a disk that is away gets no mark.
fn know_folder(conn: &Connection, docs_dir: &Path, is_new: bool) -> AppResult<()> {
    let known = settings::get(conn, MARK_SETTING)?;
    if is_new {
        // It gets its name only with the mark in it, so that it is never there without one.
        let unnamed = docs_dir.with_extension("new");
        fs::create_dir_all(&unnamed)?;
        write_mark(conn, &unnamed, known)?;
        return Ok(fs::rename(&unnamed, docs_dir)?);
    }
    if let Some(mark) = read_mark(docs_dir) {
        // The database can be newer than the folder.
        return if known.is_none() { settings::set(conn, MARK_SETTING, &mark) } else { Ok(()) };
    }
    let is_damaged = docs_dir.join(MARK).is_file();
    if is_damaged || (known.is_none() && docs_dir.is_dir() && has_an_old_file(conn, docs_dir)?) {
        write_mark(conn, docs_dir, known)?;
    }
    Ok(())
}

/// The file has its name only when it is whole and on the disk, and the database hears of it last.
fn write_mark(conn: &Connection, folder: &Path, known: Option<String>) -> AppResult<()> {
    let mark = known.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let unnamed = folder.join(format!("{MARK}-new"));
    let mut file = File::create(&unnamed)?;
    file.write_all(mark.as_bytes()).and_then(|()| file.sync_all())?;
    fs::rename(&unnamed, folder.join(MARK))?;
    settings::set(conn, MARK_SETTING, &mark)
}

/// Files that this version stored do not count: they can have come into the wrong folder.
fn has_an_old_file(conn: &Connection, docs_dir: &Path) -> AppResult<bool> {
    let docs = documents::list_all(conn)?;
    Ok(docs.is_empty() || docs.iter().any(|doc| {
        let name = Path::new(&doc.stored_path).file_name().unwrap_or_default();
        let is_old = Path::new(name).file_stem().and_then(|s| s.to_str()).is_none_or(|s| uuid::Uuid::parse_str(s).is_err());
        is_old && !name.is_empty() && docs_dir.join(name).is_file()
    }))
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
    if let Err(e) = know_folder(&conn, docs_dir, false) {
        log::warn!("start-up: the documents folder got no mark: {e}");
    }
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
    if doc.stored_path.is_empty() {
        return Ok(doc);
    }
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
    let stored = docs_dir.join(Path::new(&doc.stored_path).file_name().unwrap_or_default());
    // The finished file is there already, so what is left beside it is not needed.
    if is_copy_of(&stored, &doc)? {
        documents::move_stored(conn, id, &stored.to_string_lossy())?;
        return Ok(fs::remove_file(copy)?);
    }
    if !is_copy_of(copy, &doc)? {
        return Err(AppError::Validation(format!(
            "This is not the contract that was uploaded, so nothing was changed. Please move it away: {}",
            copy.display()
        )));
    }
    put_in_place(conn, id, copy, stored)
}

/// True for a file with the size and the hash that were recorded at the upload.
fn is_copy_of(path: &Path, doc: &Document) -> AppResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() as i64 == doc.file_size => Ok(compute_file_hash(path)? == doc.file_hash),
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(false),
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
            names.retain(|name| name != MARK);
            names.sort();
            names
        }

        fn row(&self, id: &str) -> Document {
            documents::get_by_id(&self.db.conn.lock().unwrap(), id).unwrap()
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
        let (taken, free) = (app.docs.join("taken.pdf"), app.docs.join("free.pdf"));
        for old in ["old", ""] {
            fs::write(&taken, old).unwrap();
            for rename in [rename_new, link_new] {
                assert_eq!(rename(&aside, &taken).unwrap_err().kind(), ErrorKind::AlreadyExists);
                assert_eq!(fs::read_to_string(&taken).unwrap(), old);
                rename(&aside, &free).unwrap();
                assert!(!aside.exists());
                rename(&free, &aside).unwrap();
            }
        }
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
    fn an_upload_whose_name_is_taken_gets_another() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let aside = copy_aside(&app.source("new"), &app.docs, "x").unwrap();
        fs::write(app.docs.join("x.pdf"), "").unwrap();
        let doc = add(&app.db, "x", Path::new("Lease.pdf"), &aside, &app.docs, "lease".into()).unwrap();
        assert_eq!(text(&doc), "new");
        delete(&app.db.conn.lock().unwrap(), "x").unwrap();
        assert_eq!(app.files(), ["x.pdf"], "the empty file is not the app's");
    }

    #[test]
    fn the_next_start_finishes_or_removes_what_an_upload_left() {
        let app = app();
        let docs = ["one", "two", "three"].map(|content| app.upload(content).unwrap());
        let part = |id: &str| app.docs.join(format!("{id}.part"));
        // The app stopped after the row was saved: before the file had its name, and when it had both.
        fs::rename(&docs[0].stored_path, part(&docs[0].id)).unwrap();
        fs::hard_link(&docs[1].stored_path, part(&docs[1].id)).unwrap();
        // Something damaged beside a finished file does not take its place.
        fs::write(part(&docs[2].id), "thr").unwrap();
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
        for foreign_text in [Some("something else"), Some(""), None] {
            let doc = app.upload("a contract").unwrap();
            let foreign = PathBuf::from(&doc.stored_path);
            fs::rename(&foreign, app.docs.join(unfinished_name(&doc.id))).unwrap();
            match foreign_text {
                Some(text) => fs::write(&foreign, text).unwrap(),
                None => fs::create_dir(&foreign).unwrap(),
            }
            finish_uploads(&app.db, &app.docs);
            let conn = app.db.conn.lock().unwrap();
            let doc = documents::get_by_id(&conn, &doc.id).unwrap();
            assert_eq!(text(&doc), "a contract");
            delete(&conn, &doc.id).unwrap();
            assert!(!Path::new(&doc.stored_path).exists());
            assert_eq!(fs::read_to_string(&foreign).ok().as_deref(), foreign_text);
            assert!(foreign.exists());
        }
        assert_eq!(app.files().len(), 3, "only what is not the app's: {:?}", app.files());
    }

    #[test]
    fn a_damaged_copy_is_never_given_to_a_document() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let part = app.docs.join(unfinished_name(&doc.id));
        fs::remove_file(&doc.stored_path).unwrap();
        // The same size, but other bytes.
        fs::write(&part, "a kontract").unwrap();
        finish_uploads(&app.db, &app.docs);
        assert!(settled(&app.db.conn.lock().unwrap(), &doc.id).is_err());
        assert_eq!(app.row(&doc.id).stored_path, doc.stored_path);
        assert_eq!(app.files(), [unfinished_name(&doc.id)]);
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
    fn an_empty_folder_in_place_of_the_disk_is_not_taken_for_the_app_s_own() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let away = app.dir.path().join("unmounted");
        fs::rename(&app.docs, &away).unwrap();
        fs::create_dir(&app.docs).unwrap();
        finish_uploads(&app.db, &app.docs);
        // Not even when a new upload goes into it.
        let other = app.upload("another").unwrap();
        finish_uploads(&app.db, &app.docs);
        let conn = app.db.conn.lock().unwrap();
        assert!(delete(&conn, &doc.id).is_err());
        assert!(documents::get_by_id(&conn, &doc.id).is_ok());
        delete(&conn, &other.id).unwrap();

        fs::remove_dir(&app.docs).unwrap();
        fs::rename(&away, &app.docs).unwrap();
        delete(&conn, &doc.id).unwrap();
        assert!(app.files().is_empty());
    }

    #[test]
    fn a_folder_of_an_earlier_version_is_known_by_a_file_in_it() {
        let app = app();
        fs::create_dir(&app.docs).unwrap();
        let [there, missing] = ["3f_there.pdf", "3f_missing.pdf"].map(|name| {
            let doc = app.upload(name).unwrap();
            let old_name = app.docs.join(name);
            fs::rename(&doc.stored_path, &old_name).unwrap();
            let conn = app.db.conn.lock().unwrap();
            documents::move_stored(&conn, &doc.id, &old_name.to_string_lossy()).unwrap();
            documents::get_by_id(&conn, &doc.id).unwrap()
        });
        // As an earlier version left it: no mark. First with an empty folder, as if the disk were away.
        app.run("DELETE FROM settings;");
        fs::remove_file(app.docs.join(MARK)).unwrap();
        fs::remove_file(&missing.stored_path).unwrap();
        let aside = app.dir.path().join("aside");
        fs::rename(&there.stored_path, &aside).unwrap();
        finish_uploads(&app.db, &app.docs);
        assert!(delete(&app.db.conn.lock().unwrap(), &missing.id).is_err());

        fs::rename(&aside, &there.stored_path).unwrap();
        finish_uploads(&app.db, &app.docs);
        delete(&app.db.conn.lock().unwrap(), &missing.id).unwrap();
        assert_eq!(text(&there), "3f_there.pdf");
    }

    #[test]
    fn a_damaged_mark_is_mended_and_that_of_another_folder_does_not_count() {
        let app = app();
        let docs = ["one", "two"].map(|content| app.upload(content).unwrap());
        docs.iter().for_each(|doc| fs::remove_file(&doc.stored_path).unwrap());
        let mark = fs::read_to_string(app.docs.join(MARK)).unwrap();
        fs::write(app.docs.join(MARK), uuid::Uuid::new_v4().to_string()).unwrap();
        assert!(delete(&app.db.conn.lock().unwrap(), &docs[0].id).is_err());

        // As a power cut can leave it.
        fs::write(app.docs.join(MARK), "").unwrap();
        assert!(delete(&app.db.conn.lock().unwrap(), &docs[0].id).is_err());
        finish_uploads(&app.db, &app.docs);
        assert_eq!(fs::read_to_string(app.docs.join(MARK)).unwrap(), mark);
        delete(&app.db.conn.lock().unwrap(), &docs[0].id).unwrap();

        // The folder is never there without its mark, also when making it stopped halfway before.
        fs::remove_dir_all(&app.docs).unwrap();
        fs::create_dir(app.docs.with_extension("new")).unwrap();
        app.upload("three").unwrap();
        assert_eq!(fs::read_to_string(app.docs.join(MARK)).unwrap(), mark);
        delete(&app.db.conn.lock().unwrap(), &docs[1].id).unwrap();
    }

    #[test]
    fn a_document_whose_file_is_gone_can_be_deleted() {
        let app = app();
        // The file alone is gone, the whole old home is gone, or there never was a file.
        for stored_path in [app.docs.join("a.pdf"), app.dir.path().join("old/home/a.pdf"), PathBuf::new()] {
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
