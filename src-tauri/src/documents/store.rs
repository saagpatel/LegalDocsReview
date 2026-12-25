//! The app's own copies of uploaded contracts. Each document has a file of its own, named after the
//! document, so two uploads never share or replace one.
//!
//! Earlier versions named a file after its content and the original, "1a2b3c4d_Lease.pdf", so the same
//! contract uploaded twice has one file for both.
//!
//! If the app is killed between writing the file and inserting the row, or between deleting the row
//! and removing the file, a file without a row stays.
//! Nothing looks for such a file at the start: a file without a row need not be the app's own.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use uuid::{Variant, Version};

use super::hash_of;
use crate::data_folder::{is_same, DataFolder, OpenFolder, Removed};
use crate::db::documents::{self, CreateDocument, Document};
use crate::db::Database;
use crate::error::{AppError, AppResult};

const DOCUMENTS: &str = "documents";

/// Where the app keeps its copies.
pub fn docs_dir(app_data: &Path) -> PathBuf {
    app_data.join(DOCUMENTS)
}

fn file_name(id: &str) -> String {
    format!("{id}.pdf")
}

fn stored_path(docs_dir: &Path, id: &str) -> PathBuf {
    docs_dir.join(file_name(id))
}

/// Whether an upload can have given this id. One in any other form could lead out of the folder.
fn is_uploaded(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| {
        uuid.to_string() == id && uuid.get_version() == Some(Version::Random) && uuid.get_variant() == Variant::RFC4122
    })
}

/// Copies a file into the app's folder and adds it as a document.
pub fn upload(db: &Database, source: &Path, folder: &DataFolder, contract_type: String) -> AppResult<Document> {
    let docs = folder.to_write(DOCUMENTS)?;
    save(db, source, &docs, &docs_dir(&folder.path), contract_type)
}

/// The copy is made and, after an error, removed in the open folder. The path is only what the row says.
fn save(db: &Database, source: &Path, docs: &OpenFolder, docs_dir: &Path, contract_type: String) -> AppResult<Document> {
    let id = uuid::Uuid::new_v4().to_string();
    let stored = stored_path(docs_dir, &id);
    let copy = copy_into(source, docs, &file_name(&id), &stored)?;
    add(db, &id, source, &stored, copy, contract_type).map_err(|error| undo(docs, &file_name(&id), &stored, error))
}

/// Removes the copy that this upload made, and says so if that fails: no document leads to it.
fn undo(docs: &OpenFolder, name: &str, stored: &Path, error: AppError) -> AppError {
    let left = match docs.remove(name) {
        Ok(Removed::Yes) => return error,
        Ok(_) => "something else has taken its place".into(),
        Err(left) => left.to_string(),
    };
    AppError::Validation(format!("{error}. The copy of the contract could not be removed: {} ({left})", stored.display()))
}

/// Only the content is copied. Finder's lock on the original would make a copy that cannot be
/// deleted, and its permissions could let others read the copy.
fn copy_into(source: &Path, docs: &OpenFolder, name: &str, stored: &Path) -> AppResult<File> {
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
    let mut to = docs.create(name)?;
    if let Err(e) = io::copy(&mut from, &mut to).and_then(|_| to.sync_all()) {
        drop(to);
        return Err(undo(docs, name, stored, e.into()));
    }
    Ok(to)
}

/// Hash and size are those of the finished copy, because the original can change at any time.
fn add(db: &Database, id: &str, source: &Path, stored: &Path, mut copy: File, contract_type: String) -> AppResult<Document> {
    let mut content = Vec::new();
    copy.rewind()?;
    copy.read_to_end(&mut content)?;
    // The row must lead to this very copy.
    if !fs::metadata(stored).is_ok_and(|found| copy.metadata().is_ok_and(|made| is_same(&found, &made))) {
        return Err(AppError::Validation("The data folder was moved while the app was open. Please open the app again".into()));
    }
    let new = CreateDocument {
        filename: source.file_name().map_or("unknown.pdf".into(), |n| n.to_string_lossy().to_string()),
        original_path: source.to_string_lossy().to_string(),
        stored_path: stored.to_string_lossy().to_string(),
        file_hash: hash_of(&content),
        file_size: content.len() as i64,
        contract_type,
    };
    let conn = db.conn.lock().expect("db lock poisoned");
    // Saved and read back as one: after an error there is no row, and the file can go.
    let tx = conn.unchecked_transaction()?;
    let saved = documents::insert_as(&tx, id, &new)?;
    tx.commit()?;
    Ok(saved)
}

/// The stored file of a document that is deleted already.
pub struct Leftover {
    stored: String,
    /// The app's own copy in this data folder, if that is what is stored. It is named after the
    /// document, and no other document here uses it.
    own: Option<String>,
    folder: DataFolder,
    /// This data folder's documents, if the file is somewhere else. A copied data folder still names
    /// the files of the first one, and has copies of them.
    copies: Option<PathBuf>,
    /// The folder with the text files of its reports, if it had any. They quote the contract.
    reports: Option<PathBuf>,
}

/// Deletes a document. Its row is gone for good before anybody touches its file, so no error and no
/// crash can leave a document without its file.
pub fn forget(conn: &Connection, id: &str, folder: &DataFolder) -> AppResult<Leftover> {
    let folder = folder.try_clone()?;
    // Nobody else writes from here on, so no report can come in between unnoticed.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let stored = documents::get_by_id(&tx, id)?.stored_path;
    let reports = documents::has_reports(&tx, id)?.then(|| folder.path.join("reports"));
    documents::delete(&tx, id)?;
    tx.commit()?;
    let docs = docs_dir(&folder.path);
    let own = (is_uploaded(id) && Path::new(&stored) == stored_path(&docs, id)).then(|| file_name(id));
    let copies = (!stored.is_empty() && Path::new(&stored).parent() != Some(docs.as_path())).then_some(docs);
    Ok(Leftover { stored, own, folder, copies, reports })
}

impl Leftover {
    /// Removes the file if it is the app's own. Returns what the person has to know about
    /// files that are still there. It can wait for a slow disk, so do not hold the database here.
    pub fn clean_up(self) -> Option<String> {
        // The paths can lead to another installation then.
        let is_moved = !matches!(self.folder.is_at_its_path(), Ok(true));
        let reports = self.reports.as_ref().map(|folder| match is_moved {
            true => "The text files of its reports may still be in the data folder that the app had open".into(),
            false => format!("The text files of its reports may still be in the folder {}", folder.display()),
        });
        let copies = self.copies.as_ref().filter(|_| !is_moved).map(|folder| format!("A copy of it may be in the folder {}", folder.display()));
        let notes: Vec<String> = self.remove_file().into_iter().chain(copies).chain(reports).collect();
        (!notes.is_empty()).then(|| notes.iter().map(|note| note.trim_end_matches('.')).collect::<Vec<_>>().join(". "))
    }

    fn remove_file(self) -> Option<String> {
        let Leftover { stored, own, folder, .. } = self;
        if stored.is_empty() {
            return None;
        }
        let removed = match own {
            Some(name) => folder.remove(DOCUMENTS, &name),
            None => match fs::symlink_metadata(&stored) {
                Ok(_) if matches!(folder.is_at_its_path(), Ok(true)) => return Some(format!("Its file was kept: {stored}. It comes from an earlier version or another data folder of the app, and another document may use it.")),
                found => found.map(|_| Removed::NotHere),
            },
        };
        match removed {
            Ok(Removed::Yes) => None,
            // What is at that path now can belong to another installation.
            _ if !matches!(folder.is_at_its_path(), Ok(true)) => Some(format!("Its file may still be there, but the data folder is not where it was when the app was opened. Please open the app again. The file was stored as {stored}")),
            Ok(Removed::NotHere) => Some(format!("Its file was kept, because the app has no safe way to delete it on this system. It was stored as {stored}")),
            Ok(Removed::NotAPlainFile) => Some(format!("There is a link or a folder in place of its file or of the folder it was in, which was left alone: {stored}")),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Some(format!("Its file was not found: {stored}. It may still be somewhere else, for example on a disk that is not connected or in a folder that was moved."))
            }
            Err(e) => Some(format!("Its file could not be removed ({e}). It may still be there, for example locked in Finder: {stored}")),
        }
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
        let docs = app.folder().to_write(DOCUMENTS).unwrap();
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
        let docs = app.folder().to_write(DOCUMENTS).unwrap();
        let stored = stored_path(&app.docs, "one");
        let copy = copy_into(&source, &docs, "one.pdf", &stored).unwrap();
        fs::write(&source, "changed since").unwrap();
        let doc = add(&app.db, "one", &source, &stored, copy, "lease".into()).unwrap();
        assert_eq!(text(&doc), "first");
        assert_eq!(doc.file_hash, hash_of(b"first"));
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
        let docs = app.folder().to_write(DOCUMENTS).unwrap();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o555)).unwrap();
        let error = undo(&docs, &file_name(&doc.id), stored, AppError::Validation("no".into())).to_string();
        fs::set_permissions(&app.docs, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(error.contains(&doc.stored_path), "{error}");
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

    /// Two old documents can share a file, and a copied data folder still names the files of the first.
    #[cfg(unix)]
    #[test]
    fn only_the_file_named_after_the_document_in_this_folder_is_removed() {
        let app = app();
        let docs = ["one", "one"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        let elsewhere = app.dir.path().join("first installation");
        fs::create_dir(&elsewhere).unwrap();
        for stored in [app.docs.join("3f1c9ab0_Lease.pdf"), elsewhere.join("0a1b.pdf")] {
            fs::write(&stored, "a contract").unwrap();
            let old = [0, 1].map(|_| old_row(&conn, &stored));
            for doc in &old {
                let note = app.delete(&conn, &doc.id).unwrap().unwrap();
                assert!(note.starts_with(&format!("Its file was kept: {}", stored.display())), "{note}");
                assert_eq!(note.contains("A copy of it"), !stored.starts_with(&app.docs), "{note}");
                assert_eq!(text(doc), "a contract");
            }
        }
        let gone = old_row(&conn, &elsewhere.join("gone.pdf"));
        assert!(app.delete(&conn, &gone.id).unwrap().unwrap().contains("not found"));
        assert_eq!(app.delete(&conn, &docs[0].id).unwrap(), None);
        assert!(!Path::new(&docs[0].stored_path).exists() && Path::new(&docs[1].stored_path).exists());
        // The same document seen from a copy of the data folder.
        let copy = forget(&conn, &docs[1].id, &DataFolder::open(&elsewhere).unwrap()).unwrap().clean_up();
        let copy = copy.unwrap();
        assert!(copy.contains(&docs[1].stored_path) && Path::new(&docs[1].stored_path).exists(), "{copy}");
        assert!(copy.contains(&format!("A copy of it may be in the folder {}", docs_dir(&elsewhere).display())), "{copy}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_or_a_folder_in_its_place_is_left_alone() {
        let app = app();
        let docs = ["one", "two"].map(|content| app.upload(content).unwrap());
        let target = app.source("somebody's own");
        for doc in &docs {
            fs::remove_file(&doc.stored_path).unwrap();
        }
        std::os::unix::fs::symlink(&target, &docs[0].stored_path).unwrap();
        fs::create_dir(&docs[1].stored_path).unwrap();
        for doc in &docs {
            let note = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
            assert!(note.contains("left alone") && note.contains(&doc.stored_path), "{note}");
        }
        assert_eq!(app.files().len(), 2);
        assert_eq!(fs::read_to_string(target).unwrap(), "somebody's own");
    }

    /// Another installation has a document of the same id, for example after a copy.
    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_folder_leads_to_no_delete() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        let other = app.dir.path().join("other installation");
        fs::rename(&app.docs, &other).unwrap();
        std::os::unix::fs::symlink(&other, &app.docs).unwrap();
        let note = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
        assert!(note.contains("left alone"), "{note}");
        assert_eq!(text(&doc), "a contract");
        assert!(app.upload("another").is_err());
        assert_eq!(app.files().len(), 1);
    }

    /// The app is open while the link to its data folder is pointed at a copy of it.
    #[cfg(unix)]
    #[test]
    fn a_data_folder_that_leads_to_a_copy_later_loses_nothing_there() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let [first, copy, link] = ["first", "copy", "link"].map(|name| dir.path().join(name));
        let source = dir.path().join("Lease.pdf");
        fs::write(&source, "a contract").unwrap();
        fs::create_dir(&first).unwrap();
        symlink(&first, &link).unwrap();
        let db = crate::only_one::open(&link).unwrap();
        let docs = [0, 1].map(|_| upload(&db, &source, db.folder(), "lease".into()).unwrap());
        fs::create_dir_all(docs_dir(&copy)).unwrap();
        for doc in &docs {
            fs::copy(&doc.stored_path, stored_path(&docs_dir(&copy), &doc.id)).unwrap();
        }
        let write = db.folder().to_write(DOCUMENTS).unwrap();
        let delete = |doc: &Document| forget(&db.conn.lock().unwrap(), &doc.id, db.folder()).unwrap();
        // Before the row is deleted, and between the row and the file.
        let early = delete(&docs[0]);
        fs::remove_file(&link).unwrap();
        symlink(&copy, &link).unwrap();
        assert_eq!([early.clean_up(), delete(&docs[1]).clean_up()], [None, None]);
        assert!(!db.folder().is_at_its_path().unwrap());
        // An upload that had begun, and a new one, leave nothing in either folder.
        let before = [&first, &copy].map(|folder| fs::read_dir(docs_dir(folder)).unwrap().count());
        let begun = save(&db, &source, &write, &docs_dir(&link), "lease".into());
        for refused in [begun, upload(&db, &source, db.folder(), "lease".into())] {
            assert!(refused.unwrap_err().to_string().contains("was moved"));
        }
        assert_eq!([&first, &copy].map(|folder| fs::read_dir(docs_dir(folder)).unwrap().count()), before);
        assert!(documents::list_all(&db.conn.lock().unwrap()).unwrap().is_empty());
        // No path is said as if it were the file of this document.
        fs::write(docs_dir(&copy).join("old.pdf"), "a contract").unwrap();
        let old = old_row(&db.conn.lock().unwrap(), &docs_dir(&link).join("old.pdf"));
        crate::db::reports::insert(&db.conn.lock().unwrap(), &old.id, "full_analysis", "It quotes the contract.", "text").unwrap();
        let note = delete(&old).clean_up().unwrap();
        assert!(note.contains("may still be there") && !note.contains("yourself"), "{note}");
        assert!(note.contains("text files of its reports") && !note.contains("in the folder"), "{note}");
        assert!(docs_dir(&copy).join("old.pdf").exists());
        // The same when the path leads nowhere, and the old file is somewhere else.
        let elsewhere = dir.path().join("elsewhere.pdf");
        fs::write(&elsewhere, "a contract").unwrap();
        fs::remove_file(&link).unwrap();
        let old = old_row(&db.conn.lock().unwrap(), &elsewhere);
        let note = delete(&old).clean_up().unwrap();
        assert!(note.contains("may still be there") && !note.contains("A copy of it"), "{note}");
        assert!(elsewhere.exists());
        for doc in &docs {
            assert!(!stored_path(&docs_dir(&first), &doc.id).exists());
            assert_eq!(fs::read_to_string(stored_path(&docs_dir(&copy), &doc.id)).unwrap(), "a contract");
        }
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
    fn an_id_that_no_upload_has_made_owns_no_file() {
        let app = app();
        fs::create_dir_all(&app.docs).unwrap();
        let conn = app.db.conn.lock().unwrap();
        let outside = app.dir.path().join("outside");
        for id in [outside.to_string_lossy().into_owned(), "../outside".into(), "lease".into(), "0A1B2C3D-0000-4000-8000-000000000000".into(),
            // Nil, version 1, and version 4 of another variant.
            "00000000-0000-0000-0000-000000000000".into(), "0a1b2c3d-0000-1000-8000-000000000000".into(), "0a1b2c3d-0000-4000-c000-000000000000".into()] {
            let stored = stored_path(&app.docs, &id);
            fs::write(&stored, "somebody's own").unwrap();
            let row = old_row(&conn, &stored);
            conn.execute("UPDATE documents SET id = ?1 WHERE id = ?2", [&id, &row.id]).unwrap();
            assert!(app.delete(&conn, &id).unwrap().unwrap().starts_with("Its file was kept"), "{id}");
            assert!(stored.exists(), "{id}");
        }
    }

    /// An older app does not wait for this one, and may save a report at any moment.
    #[test]
    fn a_report_that_comes_in_at_the_last_moment_is_said() {
        let app = app();
        let path = app.dir.path().join("app.db");
        let db = Database::new(&path).unwrap();
        let doc = upload(&db, &app.source("a contract"), &app.folder(), "lease".into()).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        std::thread::scope(|scope| {
            let deleted = scope.spawn(|| app.delete(&db.conn.lock().unwrap(), &doc.id).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(300));
            crate::db::reports::insert(&other, &doc.id, "full_analysis", "It quotes the contract.", "text").unwrap();
            other.execute_batch("COMMIT").unwrap();
            let note = deleted.join().unwrap();
            assert!(note.unwrap().contains("text files of its reports"));
        });
    }

    #[test]
    fn a_missing_file_still_deletes_the_document_and_is_said() {
        let app = app();
        let doc = app.upload("a contract").unwrap();
        fs::remove_file(&doc.stored_path).unwrap();
        let missing = app.delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap();
        assert!(missing.unwrap().contains(&format!("not found: {}", doc.stored_path)));
        assert!(documents::get_by_id(&app.db.conn.lock().unwrap(), &doc.id).is_err());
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
        assert!(note.contains("not found") && note.contains(". The text files of its reports may still be in the folder "), "{note}");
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
        assert!(note.contains("could not be removed") && note.contains(&doc.stored_path), "{note}");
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
}
