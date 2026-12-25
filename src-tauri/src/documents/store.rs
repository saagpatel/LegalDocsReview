//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! If the app is killed between writing the file and inserting the row, a file without a row stays.
//! Nothing looks for such a file at the start: a file without a row need not be the app's own.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use super::{compute_file_hash, get_file_size, hash_of};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::private_file;

fn stored_path(docs_dir: &Path, id: &str) -> PathBuf {
    docs_dir.join(format!("{id}.pdf"))
}

/// The PDF of a document, to be read later, when nobody waits for the database or a slow disk.
pub struct StoredPdf {
    pub stored: PathBuf,
    hash: String,
    size: i64,
}

const GONE: &str = "The PDF of this document is gone. Please upload the contract again";
const ANOTHER: &str = "The stored PDF is not the one that was uploaded, so it was not read. Please upload the contract again.";

pub fn pdf_of(doc: &Document) -> StoredPdf {
    StoredPdf { stored: PathBuf::from(&doc.stored_path), hash: doc.file_hash.clone(), size: doc.file_size }
}

impl StoredPdf {
    /// A PDF as it is there now.
    #[cfg(test)]
    pub fn at(path: &Path) -> Self {
        Self { stored: path.into(), hash: compute_file_hash(path).unwrap(), size: get_file_size(path).unwrap() }
    }

    /// The content of the PDF that was uploaded, and of no other.
    pub fn load(self) -> AppResult<Vec<u8>> {
        match open_at_once(&self.stored).and_then(|file| read_up_to(file, self.size)) {
            Ok(bytes) if hash_of(&bytes) == self.hash => Ok(bytes),
            Ok(_) => Err(AppError::Validation(ANOTHER.into())),
            Err(error) if error.kind() == ErrorKind::NotFound => Err(AppError::NotFound(GONE.into())),
            Err(error) => Err(error.into()),
        }
    }
}

/// Opening a pipe would wait for somebody who writes.
fn open_at_once(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    options.open(path)
}

fn read_up_to(file: File, size: i64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    only(file, size)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// A plain file of this size, and no more of it if it grows. Of anything else, which may never end,
/// nothing is read.
fn only(file: File, size: i64) -> io::Result<io::Take<File>> {
    let meta = file.metadata()?;
    let is_it = meta.is_file() && i64::try_from(meta.len()) == Ok(size);
    Ok(file.take(if is_it { meta.len() } else { 0 }))
}

/// The database holds the path as text. Damaged, it would lead to no file.
fn can_be_stored(path: &Path) -> AppResult<()> {
    let refused = || AppError::Validation(format!("The data folder has a name that cannot be stored: {}", path.display()));
    path.to_str().map(|_| ()).ok_or_else(refused)
}

/// Copies a file into the app's folder and adds it as a document.
pub fn upload(db: &Database, source: &Path, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    let id = uuid::Uuid::new_v4().to_string();
    let stored = stored_path(docs_dir, &id);
    can_be_stored(&stored)?;
    fs::create_dir_all(docs_dir)?;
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
    // A device may never end.
    let not_a_file = || AppError::Validation("This is not a file that can be uploaded.".into());
    if !fs::metadata(source)?.is_file() {
        return Err(not_a_file());
    }
    let mut from = open_at_once(source)?;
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

    #[cfg(unix)]
    #[test]
    fn a_folder_whose_name_cannot_be_stored_takes_no_upload() {
        use std::os::unix::ffi::OsStrExt;
        let app = app();
        let folder = app.dir.path().join(std::ffi::OsStr::from_bytes(b"data \xff"));
        let error = upload(&app.db, &app.source("a contract"), &folder, "lease".into()).unwrap_err();
        assert!(error.to_string().contains("cannot be stored"), "{error}");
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

    #[cfg(unix)]
    #[test]
    fn only_a_plain_file_of_the_uploaded_size_is_read() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let load = |stored: &Path| {
            let (done, ended) = std::sync::mpsc::channel();
            let pdf = StoredPdf { stored: stored.into(), ..pdf_of(&doc) };
            std::thread::spawn(move || done.send(pdf.load().map_err(|error| error.to_string())));
            ended.recv_timeout(std::time::Duration::from_secs(10)).expect("it waits for ever")
        };
        assert_eq!(load(Path::new(&doc.stored_path)).unwrap(), b"a contract");
        let pipe = app.dir.path().join("pipe.pdf");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: `name` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        for other in [pipe.as_path(), Path::new("/dev/zero"), app.dir.path()] {
            assert!(load(other).unwrap_err().contains("not the one that was uploaded"), "{other:?}");
        }
        // Nothing is read of a longer file, nor of a folder, whatever its size.
        let read = |path: &Path, size: i64| read_up_to(File::open(path).unwrap(), size).unwrap();
        assert_eq!(read(Path::new(&doc.stored_path), 9), b"");
        assert_eq!(read(app.dir.path(), get_file_size(app.dir.path()).unwrap()), b"");
        // Nor of what comes in after the look at the size.
        let mut growing = only(File::open(&doc.stored_path).unwrap(), 10).unwrap();
        fs::write(&doc.stored_path, "a contract that grows").unwrap();
        let mut bytes = Vec::new();
        growing.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"a contract");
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
}
