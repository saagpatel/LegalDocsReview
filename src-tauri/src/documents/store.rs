//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! Earlier versions named a file after its content and the original, "1a2b3c4d_Lease.pdf", so the same
//! contract uploaded twice has one file for both. The app never deletes such a file.
//!
//! If the app is killed between writing the file and inserting the row, or between deleting the row
//! and removing the file, a file without a row stays.
//! Nothing looks for such a file at the start: a file without a row need not be the app's own.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use uuid::{Uuid, Variant, Version};

use super::{hash_and_size, hash_of};
use crate::data_folder::{DataFolder, OpenFolder};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::{is_in_place, Database};
use crate::error::{AppError, AppResult};

const DOCUMENTS: &str = "documents";

fn file_name(id: &str) -> String {
    format!("{id}.pdf")
}

/// How the file of a document is called for the person and in its row. The app goes to it through the
/// open folder.
fn stored_path(folder: &DataFolder, id: &str) -> PathBuf {
    folder.path.join(DOCUMENTS).join(file_name(id))
}

/// Whether an upload can have given this id. One in any other form could lead out of the folder.
fn is_uploaded(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| {
        uuid.to_string() == id && uuid.get_version() == Some(Version::Random) && uuid.get_variant() == Variant::RFC4122
    })
}

/// The PDF of a document, to be read later, when nobody waits for the database or a slow disk.
pub struct StoredPdf {
    name: Option<String>,
    folder: Option<DataFolder>,
    pub stored: PathBuf,
    hash: String,
    size: i64,
}

const GONE: &str = "The PDF of this document is gone. Please upload the contract again";
const ANOTHER: &str = "The stored PDF is not the one that was uploaded, so it was not read. Please upload the contract again.";

pub fn pdf_of(db: &Database, doc: &Document) -> AppResult<StoredPdf> {
    Ok(StoredPdf {
        name: is_uploaded(&doc.id).then(|| file_name(&doc.id)),
        folder: db.folder_if_any().map(|folder| folder.try_clone()).transpose()?,
        stored: PathBuf::from(&doc.stored_path),
        hash: doc.file_hash.clone(),
        size: doc.file_size,
    })
}

impl StoredPdf {
    /// A PDF as it is there now.
    #[cfg(test)]
    pub fn at(path: &Path) -> Self {
        Self { name: None, folder: None, stored: path.into(), hash: super::compute_file_hash(path).unwrap(), size: fs::metadata(path).unwrap().len() as i64 }
    }

    /// The content of the PDF that was uploaded, and of no other. The app's own file for the document in
    /// this data folder comes first. The stored path counts only for documents of earlier versions, and
    /// when the own file is gone or changed. In a copied data folder it still names the files of the
    /// first one.
    pub fn load(self) -> AppResult<Vec<u8>> {
        let own = self.load_own();
        if let Ok(Some(bytes)) = own {
            return Ok(bytes);
        }
        match open_at_once(&self.stored).and_then(|file| read_up_to(file, self.size)) {
            Ok(bytes) if hash_of(&bytes) == self.hash => Ok(bytes),
            Ok(_) => Err(AppError::Validation(ANOTHER.into())),
            Err(error) if error.kind() == ErrorKind::NotFound => match own {
                // Its own file is there, but it is another one.
                Ok(_) => Err(AppError::Validation(ANOTHER.into())),
                Err(error) if error.kind() == ErrorKind::NotFound => Err(AppError::NotFound(GONE.into())),
                Err(error) => Err(error.into()),
            },
            Err(error) => Err(error.into()),
        }
    }

    /// `None` when the file is not the one that was uploaded.
    fn load_own(&self) -> io::Result<Option<Vec<u8>>> {
        let (Some(name), Some(folder)) = (&self.name, &self.folder) else { return Err(ErrorKind::NotFound.into()) };
        let bytes = read_up_to(folder.folder(DOCUMENTS)?.open(name)?, self.size)?;
        Ok((hash_of(&bytes) == self.hash).then_some(bytes))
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

/// Copies a file into the app's folder and adds it as a document. The copy is made, read and, after
/// an error, removed in the open folder, so it does not matter where its path leads meanwhile.
pub fn upload(db: &Database, source: &Path, folder: &DataFolder, contract_type: String) -> AppResult<Document> {
    let docs = folder.folder_or_create(DOCUMENTS)?;
    let id = Uuid::new_v4().to_string();
    let stored = stored_path(folder, &id);
    let copy = copy_into(source, &docs, &file_name(&id), &stored)?;
    add(db, &id, source, &stored, copy, contract_type).map_err(|error| undo(&docs, &file_name(&id), &stored, error))
}

/// Removes the copy that this upload made, and says so if that fails: no document leads to it.
fn undo(docs: &OpenFolder, name: &str, stored: &Path, error: AppError) -> AppError {
    match docs.remove(name) {
        Ok(()) => error,
        Err(left) => AppError::Validation(format!("{error}. The copy of the contract could not be removed: {} ({left})", stored.display())),
    }
}

/// Only the content is copied. Finder's lock on the original would make a copy that cannot be
/// deleted, and its permissions could let others read the copy.
fn copy_into(source: &Path, docs: &OpenFolder, name: &str, stored: &Path) -> AppResult<File> {
    // A device may never end.
    let not_a_file = || AppError::Validation("This is not a file that can be uploaded.".into());
    if !fs::metadata(source)?.is_file() {
        return Err(not_a_file());
    }
    let mut from = open_at_once(source)?;
    if !from.metadata()?.is_file() {
        return Err(not_a_file());
    }
    let mut to = docs.create(name)?;
    if let Err(e) = io::copy(&mut from, &mut to).and_then(|_| to.sync_all()) {
        drop(to);
        return Err(undo(docs, name, stored, e.into()));
    }
    Ok(to)
}

/// Hash and size are those of the finished copy, because the original can change at any time.
fn add(db: &Database, id: &str, source: &Path, stored: &Path, mut copy: File, contract_type: String) -> AppResult<Document> {
    copy.rewind()?;
    let (file_hash, file_size) = hash_and_size(&mut copy)?;
    let new = CreateDocument {
        filename: source.file_name().map_or("unknown.pdf".into(), |n| n.to_string_lossy().to_string()),
        original_path: source.to_string_lossy().to_string(),
        stored_path: stored.to_string_lossy().to_string(),
        file_hash,
        file_size,
        contract_type,
    };
    let conn = db.conn.lock().expect("db lock poisoned");
    // Saved and read back as one: after an error there is no row, and the file can go.
    let tx = conn.unchecked_transaction()?;
    let saved = documents::insert_as(&tx, id, &new)?;
    tx.commit()?;
    Ok(saved)
}

/// What is left of a document that is deleted already.
pub struct Leftover {
    id: String,
    stored: String,
    folder: DataFolder,
    has_reports: bool,
}

/// Deletes a document. Its row is gone for good before anybody touches its file, so no error and no
/// crash can leave a document without its file.
pub fn forget(conn: &Connection, id: &str, folder: &DataFolder) -> AppResult<Leftover> {
    let folder = folder.try_clone()?;
    // Nobody else writes from here on, so no report can come in between unnoticed.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    // Not before that, because the wait for the database can take seconds.
    if !is_in_place(&folder, conn)? {
        return Err(AppError::Validation("The data folder was moved or changed while the app was open, so nothing was deleted. Please close the app and open it again.".into()));
    }
    let stored = documents::get_by_id(&tx, id)?.stored_path;
    let has_reports = documents::has_reports(&tx, id)?;
    documents::delete(&tx, id)?;
    tx.commit()?;
    Ok(Leftover { id: id.into(), stored, folder, has_reports })
}

impl Leftover {
    /// Removes the file that is named after the document in the app's open folder, and no other: any
    /// other can belong to another document or another installation. Returns what the person has to
    /// know about files that are still there. It can wait for a slow disk, so do not hold the
    /// database here.
    pub fn clean_up(self) -> Option<String> {
        let own = stored_path(&self.folder, &self.id);
        let removed = match is_uploaded(&self.id) {
            true => self.folder.folder(DOCUMENTS).and_then(|docs| docs.remove(&file_name(&self.id))),
            false => Err(ErrorKind::NotFound.into()),
        };
        let file = match removed {
            Ok(()) => None,
            Err(e) if e.kind() != ErrorKind::NotFound => {
                // Finder can lock a file, and the system then says only that it is not permitted.
                let locked = if cfg!(target_os = "macos") && e.kind() == ErrorKind::PermissionDenied { ", maybe because it is locked in Finder" } else { "" };
                Some(format!("Its file could not be removed ({e}){locked}. It was stored as {}", own.display()))
            }
            Err(_) if self.stored.is_empty() => None,
            Err(_) if Path::new(&self.stored) == own => Some(format!("Its file was not found. It was stored as {}", self.stored)),
            Err(_) => {
                let says = format!("The app did not remove a file from an earlier version or another data folder. It was stored as {}", self.stored);
                // The stored path can be an old one of this data folder.
                Some(match self.folder.with_same_name(DOCUMENTS, Path::new(&self.stored)) {
                    Some(here) => format!("{says}. A PDF of that name is still in {}", here.display()),
                    None => says,
                })
            }
        };
        let reports = self.has_reports.then(|| format!("The text files of its reports were kept. They were stored in {}", self.folder.path.join("reports").display()));
        let notes: Vec<String> = file.into_iter().chain(reports).collect();
        (!notes.is_empty()).then(|| notes.join(". "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::compute_file_hash;
    #[cfg(unix)]
    use crate::testsupport::pdfgen::build_pdf;

    struct App {
        dir: tempfile::TempDir,
        docs: PathBuf,
        db: Database,
    }

    fn app() -> App {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("documents");
        App { docs, db: Database::new(&dir.path().join("legal_docs_review.db")).unwrap(), dir }
    }

    impl App {
        fn source(&self, content: &str) -> PathBuf {
            let source = self.dir.path().join("Lease.pdf");
            fs::write(&source, content).unwrap();
            source
        }

        fn folder(&self) -> DataFolder {
            DataFolder::open(self.dir.path()).unwrap()
        }

        fn upload(&self, content: &str) -> AppResult<Document> {
            upload(&self.db, &self.source(content), &self.folder(), "lease".into())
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
        let docs = app.folder().folder_or_create(DOCUMENTS).unwrap();
        let taken = app.docs.join("taken.pdf");
        fs::write(&taken, "old").unwrap();
        assert!(copy_into(&app.source("new"), &docs, "taken.pdf", &taken).is_err());
        assert_eq!(fs::read_to_string(&taken).unwrap(), "old");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_a_copy() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let source = app.source("a contract");
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        let doc = upload(&app.db, &source, &app.folder(), "lease".into()).unwrap();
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
        let doc = upload(&app.db, &source, &app.folder(), "lease".into()).unwrap();
        fs::remove_file(&doc.stored_path).expect("the copy is not locked");
    }

    #[test]
    fn the_hash_and_size_are_those_of_the_copy() {
        let app = app();
        let source = app.source("first");
        let docs = app.folder().folder_or_create(DOCUMENTS).unwrap();
        let stored = stored_path(&app.folder(), "one");
        let copy = copy_into(&source, &docs, "one.pdf", &stored).unwrap();
        fs::write(&source, "changed since").unwrap();
        let doc = add(&app.db, "one", &source, &stored, copy, "lease".into()).unwrap();
        assert_eq!(text(&doc), "first");
        assert_eq!(doc.file_hash, compute_file_hash(Path::new(&doc.stored_path)).unwrap());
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
            let refused = upload(&app.db, source, &app.folder(), "lease".into());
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
            let pdf = StoredPdf { stored: stored.into(), ..pdf_of(&app.db, &doc).unwrap() };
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
        assert_eq!(read(app.dir.path(), fs::metadata(app.dir.path()).unwrap().len() as i64), b"");
        // Nor of what comes in after the look at the size.
        let mut growing = only(File::open(&doc.stored_path).unwrap(), 10).unwrap();
        fs::write(&doc.stored_path, "a contract that grows").unwrap();
        let mut bytes = Vec::new();
        growing.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"a contract");
    }

    #[cfg(unix)]
    #[test]
    fn an_upload_that_fails_leaves_neither_a_file_nor_a_row() {
        let app = app();
        let kept = app.upload("kept").unwrap();
        assert!(upload(&app.db, &app.dir.path().join("missing.pdf"), &app.folder(), "lease".into()).is_err());
        assert!(upload(&app.db, app.dir.path(), &app.folder(), "lease".into()).is_err());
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
        let docs = app.folder().folder_or_create(DOCUMENTS).unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let error = undo(&docs, &file_name(&doc.id), stored, AppError::Validation("no".into())).to_string();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(error.contains(&doc.stored_path), "{error}");
    }

    /// An open installation with one document that is read, and the PDF it was uploaded from.
    #[cfg(unix)]
    fn installation(folder: &Path) -> (Database, PathBuf, Document) {
        let db = crate::only_one::open(folder).unwrap();
        let source = folder.with_extension("pdf");
        fs::write(&source, build_pdf(&[vec!["Rent is due monthly.".to_string()]])).unwrap();
        let doc = upload(&db, &source, db.folder(), "lease".into()).unwrap();
        (db, source, doc)
    }

    #[cfg(unix)]
    fn copy_folder(from: &Path, to: &Path) {
        fs::create_dir(to).unwrap();
        for entry in fs::read_dir(from).unwrap().map(|entry| entry.unwrap()) {
            let to = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_folder(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }

    #[cfg(unix)]
    fn pdfs(folder: &Path) -> usize {
        fs::read_dir(folder.join(DOCUMENTS)).unwrap().count()
    }

    #[cfg(unix)]
    #[test]
    fn a_copied_data_folder_reads_its_own_files() {
        use crate::commands::document_commands::{document_pages, extract_text_for};
        let dir = tempfile::tempdir().unwrap();
        let [first, copy] = ["first", "copy"].map(|name| dir.path().join(name));
        let (db, source, doc) = installation(&first);
        let second = upload(&db, &source, db.folder(), "lease".into()).unwrap();
        drop(db);
        copy_folder(&first, &copy);
        for doc in [&doc, &second] {
            fs::remove_file(&doc.stored_path).unwrap();
        }
        let db = crate::only_one::open(&copy).unwrap();
        let run = |id: &str| tauri::async_runtime::block_on(extract_text_for(&db, id));
        assert!(run(&doc.id).unwrap().raw_text.unwrap().contains("Rent is due monthly."));
        // The other way to a PDF: pages that an older build did not store.
        db.conn.lock().unwrap().execute("DELETE FROM document_pages", []).unwrap();
        assert_eq!(tauri::async_runtime::block_on(document_pages(&db, &doc.id)).unwrap().pages.len(), 1);
        // The third way: a comparison looks at the PDFs again.
        run(&second.id).unwrap();
        let compared = tauri::async_runtime::block_on(crate::analysis::compare::compare_documents(&db, &doc.id, &second.id)).unwrap();
        assert!(!compared.differences.contains("could not be checked again"), "{}", compared.differences);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_uploaded_pdf_is_read_and_the_rest_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let (db, source, mut doc) = installation(&dir.path().join("first"));
        let uploaded = fs::read(&source).unwrap();
        let own = PathBuf::from(&doc.stored_path);
        let elsewhere = dir.path().join("elsewhere.pdf");
        doc.stored_path = elsewhere.to_string_lossy().into();
        let load = |doc: &Document| pdf_of(&db, doc).unwrap().load().map_err(|error| error.to_string());
        assert_eq!(load(&doc).unwrap(), uploaded);
        // Its own file is another one now, and then a link, and then gone: the stored path counts.
        let other = |path: &Path| fs::write(path, "something else").unwrap();
        for spoil in [other, |path: &Path| std::os::unix::fs::symlink("/nowhere", path).unwrap(), |_: &Path| ()] {
            fs::remove_file(&own).unwrap();
            spoil(&own);
            fs::write(&elsewhere, &uploaded).unwrap();
            assert_eq!(load(&doc).unwrap(), uploaded);
            other(&elsewhere);
            assert!(load(&doc).unwrap_err().contains("not the one that was uploaded"));
            let _ = fs::remove_file(&own);
            other(&own);
        }
        fs::remove_file(&elsewhere).unwrap();
        assert!(load(&doc).unwrap_err().contains("not the one that was uploaded"));
        fs::remove_file(&own).unwrap();
        assert!(load(&doc).unwrap_err().contains("The PDF of this document is gone"));
        // A link in place of the whole folder is named, not followed.
        let docs = own.parent().unwrap();
        let away = dir.path().join("away");
        fs::rename(docs, &away).unwrap();
        fs::write(away.join(own.file_name().unwrap()), &uploaded).unwrap();
        std::os::unix::fs::symlink(&away, docs).unwrap();
        let error = load(&doc).unwrap_err();
        assert!(error.contains("documents is a link"), "{error}");
    }

    const OTHER_IDS: [&str; 6] = ["../outside", "lease", "0A1B2C3D-0000-4000-8000-000000000000",
        // Nil, version 1, and version 4 of another variant.
        "00000000-0000-0000-0000-000000000000", "0a1b2c3d-0000-1000-8000-000000000000", "0a1b2c3d-0000-4000-c000-000000000000"];

    #[cfg(unix)]
    #[test]
    fn an_id_that_no_upload_has_made_names_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let (db, _, doc) = installation(&dir.path().join("first"));
        let docs = db.folder().path.join(DOCUMENTS);
        for id in OTHER_IDS {
            fs::copy(&doc.stored_path, docs.join(file_name(id))).unwrap();
            let other = Document { id: id.into(), stored_path: String::new(), ..doc.clone() };
            assert!(pdf_of(&db, &other).unwrap().load().is_err(), "{id}");
        }
        let own = Document { stored_path: String::new(), ..doc };
        assert!(pdf_of(&db, &own).unwrap().load().is_ok());
    }

    /// The upload waits for the database while a copy takes the place of the data folder.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_moves_during_an_upload_does_not_matter() {
        for breaks in ["", "CREATE TRIGGER no BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;"] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy, away] = ["first", "copy", "away"].map(|name| dir.path().join(name));
            let (db, source, _) = installation(&first);
            copy_folder(&first, &copy);
            let conn = db.conn.lock().unwrap();
            conn.execute_batch(breaks).unwrap();
            let doc = std::thread::scope(|scope| {
                let upload = scope.spawn(|| upload(&db, &source, db.folder(), "lease".into()));
                let started = std::time::Instant::now();
                while pdfs(&first) == 1 && started.elapsed().as_secs() < 30 {
                    std::thread::yield_now();
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
                fs::rename(&first, &away).unwrap();
                fs::rename(&copy, &first).unwrap();
                if let Some(new) = fs::read_dir(away.join(DOCUMENTS)).unwrap().map(|entry| entry.unwrap().file_name()).find(|name| !first.join(DOCUMENTS).join(name).exists()) {
                    // What an undo by the path would take away.
                    fs::write(first.join(DOCUMENTS).join(new), "of the copy").unwrap();
                }
                drop(conn);
                upload.join().unwrap()
            });
            assert_eq!(pdfs(&first), 2, "nothing of the copy is gone");
            assert_eq!(pdfs(&away), if breaks.is_empty() { 2 } else { 1 });
            if let Ok(doc) = doc {
                // At once, and not only after a restart.
                let read = tauri::async_runtime::block_on(crate::commands::document_commands::extract_text_for(&db, &doc.id));
                assert!(read.unwrap().raw_text.unwrap().contains("Rent is due monthly."));
            } else {
                assert!(!breaks.is_empty());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_folder_takes_no_upload() {
        let app = app();
        let other = app.dir.path().join("other installation");
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &app.docs).unwrap();
        assert!(app.upload("a contract").unwrap_err().to_string().contains("documents is a link"));
        assert!(app.files().is_empty());
    }

    /// The stored path is damaged there, but nobody needs it. The disks of a Mac take no such name.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_whose_name_is_not_utf_8_takes_an_upload() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(std::ffi::OsStr::from_bytes(b"data \xff"));
        let db = crate::only_one::open(&folder).unwrap();
        let source = dir.path().join("Lease.pdf");
        fs::write(&source, "a contract").unwrap();
        let doc = upload(&db, &source, db.folder(), "lease".into()).unwrap();
        assert_eq!(pdf_of(&db, &doc).unwrap().load().unwrap(), b"a contract");
    }

    #[cfg(not(unix))]
    #[test]
    fn where_no_delete_is_safe_a_failed_upload_is_kept_and_said() {
        let app = app();
        app.run("CREATE TRIGGER no BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no'); END;");
        let error = app.upload("a contract").unwrap_err().to_string();
        assert!(error.contains("no safe way") && error.contains(&app.files()[0]), "{error}");
    }
    impl App {
        fn delete(&self, conn: &Connection, id: &str) -> AppResult<Option<String>> {
            Ok(forget(conn, id, &self.folder())?.clean_up())
        }
    }

    fn old_row(conn: &Connection, stored: &Path) -> Document {
        documents::insert(conn, &CreateDocument {
            filename: "Lease.pdf".into(),
            original_path: "/elsewhere/Lease.pdf".into(),
            stored_path: stored.to_string_lossy().into_owned(),
            file_hash: "3f1c9ab0".into(),
            file_size: 10,
            contract_type: "lease".into(),
        }).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_file_stored_under_the_old_path_of_the_data_folder_is_said_where_it_is() {
        let app = app();
        app.upload("one").unwrap();
        let conn = app.db.conn.lock().unwrap();
        let old = Path::new("/no such folder/documents/3f1c9ab0_Lease.pdf");
        let says = format!("The app did not remove a file from an earlier version or another data folder. It was stored as {}", old.display());
        let doc = old_row(&conn, old);
        assert_eq!(app.delete(&conn, &doc.id).unwrap().as_ref(), Some(&says));
        let own = app.docs.join("3f1c9ab0_Lease.pdf");
        fs::write(&own, "a contract").unwrap();
        let doc = old_row(&conn, old);
        let here = app.docs.canonicalize().unwrap();
        assert_eq!(app.delete(&conn, &doc.id).unwrap(), Some(format!("{says}. A PDF of that name is still in {}", here.display())));
        assert_eq!(fs::read_to_string(own).unwrap(), "a contract");
    }

    /// Two old documents can share a file, and an old app that still runs can add a third.
    #[cfg(unix)]
    #[test]
    fn a_file_of_an_earlier_version_is_never_removed() {
        let app = app();
        let docs = ["one", "one"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        for stored in [app.docs.join("3f1c9ab0_Lease.pdf"), app.dir.path().join("somewhere else.pdf")] {
            fs::write(&stored, "a contract").unwrap();
            let old = [0, 1].map(|_| old_row(&conn, &stored));
            for doc in &old {
                let note = app.delete(&conn, &doc.id).unwrap().unwrap();
                assert!(note.contains("did not remove") && note.contains(&format!("It was stored as {}", doc.stored_path)), "{note}");
                assert_eq!(text(doc), "a contract");
            }
        }
        // A document of this version still loses its own file, and only that.
        assert_eq!(app.delete(&conn, &docs[0].id).unwrap(), None);
        assert!(!Path::new(&docs[0].stored_path).exists() && text(&docs[1]) == "one");
    }

    #[cfg(unix)]
    #[test]
    fn deleting_in_one_installation_keeps_the_file_of_its_copy() {
        for delete_in_the_copy in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy] = ["first", "copy"].map(|name| dir.path().join(name));
            let (db, _, doc) = installation(&first);
            drop(db);
            copy_folder(&first, &copy);
            let (here, there) = if delete_in_the_copy { (&copy, &first) } else { (&first, &copy) };
            let db = crate::only_one::open(here).unwrap();
            let note = forget(&db.conn.lock().unwrap(), &doc.id, db.folder()).unwrap().clean_up();
            assert_eq!((note, pdfs(here), pdfs(there)), (None, 0, 1));
            let db = crate::only_one::open(there).unwrap();
            let read = tauri::async_runtime::block_on(crate::commands::document_commands::extract_text_for(&db, &doc.id));
            assert!(read.unwrap().raw_text.unwrap().contains("Rent is due monthly."));
        }
    }

    /// Before the row is deleted, and between the row and the file.
    #[cfg(unix)]
    #[test]
    fn a_copy_that_takes_the_place_of_the_data_folder_loses_nothing() {
        for (moves_early, by_link) in [(true, false), (false, false), (true, true), (false, true)] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy, away, link] = ["first", "copy", "away", "link"].map(|name| dir.path().join(name));
            fs::create_dir(&first).unwrap();
            std::os::unix::fs::symlink(&first, &link).unwrap();
            let (db, _, doc) = installation(&link);
            copy_folder(&first, &copy);
            let move_it = || if by_link {
                fs::remove_file(&link).unwrap();
                std::os::unix::fs::symlink(&copy, &link).unwrap();
            } else {
                fs::rename(&first, &away).unwrap();
                fs::rename(&copy, &first).unwrap();
            };
            if moves_early {
                move_it();
            }
            let forgotten = forget(&db.conn.lock().unwrap(), &doc.id, db.folder());
            if !moves_early {
                move_it();
            }
            let (own, other) = if by_link { (&first, &copy) } else { (&away, &first) };
            assert_eq!(forgotten.is_err(), moves_early);
            if let Ok(leftover) = forgotten {
                assert_eq!(leftover.clean_up(), None);
            }
            assert_eq!((pdfs(own), pdfs(other)), (usize::from(moves_early), 1));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_or_a_folder_in_its_place_is_left_alone() {
        let app = app();
        let docs = ["one", "two", "three"].map(|content| app.upload(content).unwrap());
        let target = app.source("somebody's own");
        for doc in &docs[..2] {
            fs::remove_file(&doc.stored_path).unwrap();
        }
        std::os::unix::fs::symlink(&target, &docs[0].stored_path).unwrap();
        fs::create_dir(&docs[1].stored_path).unwrap();
        let conn = app.db.conn.lock().unwrap();
        for doc in &docs[..2] {
            let note = app.delete(&conn, &doc.id).unwrap().unwrap();
            assert!(note.contains("in its place") && note.contains(&doc.stored_path) && !note.contains("Finder"), "{note}");
        }
        assert_eq!(app.files().len(), 3);
        assert_eq!(fs::read_to_string(target).unwrap(), "somebody's own");
        // The same for the whole folder: another installation has a document of the same id.
        let other = app.dir.path().join("other installation");
        fs::rename(&app.docs, &other).unwrap();
        std::os::unix::fs::symlink(&other, &app.docs).unwrap();
        assert!(app.delete(&conn, &docs[2].id).unwrap().unwrap().contains("could not be removed"));
        assert_eq!(text(&docs[2]), "three");
    }

    #[test]
    fn an_id_that_no_upload_has_made_owns_no_file() {
        let app = app();
        fs::create_dir_all(&app.docs).unwrap();
        let conn = app.db.conn.lock().unwrap();
        // Joined to the folder, an absolute path would take its place.
        assert!(!is_uploaded(&app.dir.path().join("outside").to_string_lossy()));
        for id in OTHER_IDS {
            let stored = app.docs.join(file_name(id));
            fs::write(&stored, "somebody's own").unwrap();
            let row = old_row(&conn, &stored);
            conn.execute("UPDATE documents SET id = ?1 WHERE id = ?2", [id, &row.id]).unwrap();
            assert!(app.delete(&conn, id).unwrap().is_some(), "{id}");
            assert!(stored.exists(), "{id}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn report_files_that_stay_are_said() {
        let app = app();
        let [with, without] = ["one", "two"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        crate::db::reports::insert(&conn, &with.id, "full_analysis", "It quotes the contract.", "text").unwrap();
        assert_eq!(app.delete(&conn, &without.id).unwrap(), None);
        fs::remove_file(&with.stored_path).unwrap();
        let note = app.delete(&conn, &with.id).unwrap().unwrap();
        assert!(note.contains("was not found") && note.contains(". The text files of its reports were kept"), "{note}");
    }

    #[cfg(not(unix))]
    #[test]
    fn where_no_delete_is_safe_the_file_is_kept_and_said() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let note = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
        assert!(note.contains("no safe way") && note.contains(&doc.stored_path), "{note}");
        assert_eq!(text(&doc), "a contract");
    }

    #[test]
    fn a_missing_file_still_deletes_the_document_and_is_said() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::remove_file(&doc.stored_path).unwrap();
        let missing = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(missing.unwrap().contains(&format!("not found. It was stored as {}", doc.stored_path)));
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_err());
    }

    #[test]
    fn an_empty_stored_path_is_deleted_with_no_missing_file() {
        let app = app();
        let conn = app.db.conn.lock().unwrap();
        let doc = old_row(&conn, Path::new(""));
        assert_eq!(app.delete(&conn, &doc.id).unwrap(), None);
        assert!(documents::get_by_id(&conn, &doc.id).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_removed_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let note = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(note.contains("could not be removed") && note.contains(&doc.stored_path) && note.contains("Finder") == cfg!(target_os = "macos"), "{note}");
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_err());
        assert_eq!(text(&doc), "a contract");
    }

    /// Refused at once, and only when everything is written for good.
    #[cfg(unix)]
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
            app.run(&format!("INSERT INTO comparisons (id, document_a_id, comparison_type, differences) VALUES ('c', '{}', 'exact_words', '[]');", doc.id));
            let comparisons = || app.db.conn.lock().unwrap().query_row("SELECT COUNT(*) FROM comparisons", [], |row| row.get::<_, i64>(0)).unwrap();
            app.run(breaks);
            assert!(app.delete(&app.db.conn.lock().unwrap(), &doc.id).is_err(), "{breaks}");
            app.run(mended);
            assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_ok());
            assert_eq!(text(&doc), "a contract");
            assert_eq!(comparisons(), 1, "{breaks}");
            assert_eq!(app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap(), None);
            assert!(app.files().is_empty() && comparisons() == 0);
        }
    }

    /// An older app does not wait for this one, and may save a report at any moment.
    #[test]
    fn a_report_that_comes_in_at_the_last_moment_is_said() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let other = Connection::open(app.dir.path().join("legal_docs_review.db")).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        std::thread::scope(|scope| {
            let deleted = scope.spawn(|| app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(300));
            crate::db::reports::insert(&other, &doc.id, "full_analysis", "It quotes the contract.", "text").unwrap();
            other.execute_batch("COMMIT").unwrap();
            let note = deleted.join().unwrap();
            assert!(note.unwrap().contains("text files of its reports"));
        });
    }
}
