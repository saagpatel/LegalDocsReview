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
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use unicode_normalization::UnicodeNormalization;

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

/// The stored file of a document that is deleted already.
pub struct Leftover {
    stored: String,
    is_shared: bool,
    /// The folder with the text files of its reports, if it had any. They quote the contract.
    reports: Option<PathBuf>,
}

/// Deletes a document. Its row is gone for good before anybody touches its file, so no error and no
/// crash can leave a document without its file.
pub fn forget(conn: &Connection, id: &str, reports_dir: &Path) -> AppResult<Leftover> {
    let stored = documents::get_by_id(conn, id)?.stored_path;
    let reports = documents::has_reports(conn, id)?.then(|| reports_dir.to_path_buf());
    let tx = conn.unchecked_transaction()?;
    documents::delete(&tx, id)?;
    // No upload gives a file this name again, so what is true now stays true.
    let is_shared = documents::stored_paths(&tx)?.iter().any(|other| may_be_one_file(&stored, other));
    tx.commit()?;
    Ok(Leftover { stored, is_shared, reports })
}

/// Whether two stored paths may lead to one file in the app's folder. Only names count: the app makes
/// no links there. Many disks see no difference between "Lease" and "LEASE", "sale" and "ſale" or two
/// ways to write "ü", and each has its own idea of the rest. So only plain letters and digits count.
/// Taking two names for one keeps a file and says so; telling them apart would remove it.
fn may_be_one_file(a: &str, b: &str) -> bool {
    let name = |path: &str| Path::new(path).file_name().map(|name| letters_of(&name.to_string_lossy()));
    name(a).is_some() && name(a) == name(b)
}

/// The plain letters and digits, without case and accents. The capital "ẞ" becomes "ss" only when it is made small first.
fn letters_of(name: &str) -> String {
    let small = name.nfd().collect::<String>().to_lowercase().to_uppercase().to_lowercase();
    small.nfd().filter(char::is_ascii_alphanumeric).collect()
}

impl Leftover {
    /// Removes the file, unless another document may use it. Returns what the person has to know about
    /// files that are still there. It can wait for a slow disk, so do not hold the database here.
    pub fn clean_up(self) -> Option<String> {
        let reports = self.reports.as_ref().map(|folder| format!("The text files of its reports may still be in the folder {}", folder.display()));
        let notes: Vec<String> = self.remove_file().into_iter().chain(reports).collect();
        (!notes.is_empty()).then(|| notes.iter().map(|note| note.trim_end_matches('.')).collect::<Vec<_>>().join(". "))
    }

    fn remove_file(self) -> Option<String> {
        let Leftover { stored, is_shared, .. } = self;
        if stored.is_empty() {
            return None;
        }
        if is_shared {
            return Some(format!("Its file was kept, because another document may use it: {stored}"));
        }
        // A link or a folder is not what the app has put there. If one takes the place of the file right
        // after this look, `remove_file` removes at most the link itself, and never what it leads to.
        let removed = match fs::symlink_metadata(&stored) {
            Ok(entry) if !entry.is_file() => return Some(format!("There is a link or a folder in place of its file, which was left alone: {stored}")),
            Ok(_) => fs::remove_file(&stored),
            Err(error) => Err(error),
        };
        match removed {
            Ok(()) => None,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Some(format!("Its file was not found: {stored}. It may still be somewhere else, for example on a disk that is not connected or in a folder that was moved."))
            }
            Err(e) => Some(format!("Its file could not be removed ({e}). It is still there, maybe locked in Finder: {stored}")),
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
        Ok(forget(conn, id, Path::new("/app/reports"))?.clean_up())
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

    #[test]
    fn a_file_that_two_old_uploads_share_stays_until_the_last_one_is_deleted() {
        let names = [
            ["Lease", "Lease"], ["Lease", "LEASE"], ["B\u{fc}ro", "Bu\u{308}ro"], ["B\u{fc}ro", "BU\u{308}RO"], ["sale", "\u{17f}ale"],
            ["Stra\u{df}e", "STRASSE"], ["Stra\u{df}e", "STRA\u{1e9e}E"], ["\u{212a}ing", "king"], ["Lease", "Le\u{200c}ase"], ["Lease", "\u{feff}Lease"], ["\u{10a0}", "\u{10d0}"],
        ];
        for [one, two] in names.into_iter().flat_map(|[a, b]| [[a, b], [b, a]]).map(|pair| pair.map(|name| format!("3f1c9ab0_{name}.pdf"))) {
            let app = app();
            fs::create_dir_all(&app.docs).unwrap();
            fs::write(app.docs.join(&one), "a contract").unwrap();
            let conn = app.db.conn.lock().unwrap();
            let [first, second] = [&one, &two].map(|name| old_row(&conn, &app.docs.join(name)));
            let note = delete(&conn, &second.id).unwrap();
            assert_eq!(note, Some(format!("Its file was kept, because another document may use it: {}", second.stored_path)), "{two}");
            assert_eq!(text(&first), "a contract");
            assert_eq!(delete(&conn, &first.id).unwrap(), None);
            drop(conn);
            assert!(app.files().is_empty());
        }
    }

    #[test]
    fn a_file_of_its_own_goes_whatever_else_is_there() {
        let app = app();
        let docs = ["one", "one", "two"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        old_row(&conn, Path::new(""));
        // The same content under two names, and one name for two contents.
        let old = ["3f1c9ab0_B\u{fc}ro.pdf", "3f1c9ab0_M\u{e4}rz.pdf", "77aa00ff_B\u{fc}ro.pdf"].map(|name| {
            fs::write(app.docs.join(name), "old").unwrap();
            old_row(&conn, &app.docs.join(name))
        });
        for doc in [&docs[0], &old[0], &old[1], &old[2]] {
            assert_eq!(delete(&conn, &doc.id).unwrap(), None);
        }
        drop(conn);
        assert_eq!(app.files().len(), 2);
        assert_eq!([&docs[1], &docs[2]].map(text), ["one", "two"]);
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
            let note = delete(&app.db.conn.lock().unwrap(), &doc.id).unwrap().unwrap();
            assert!(note.contains("left alone") && note.contains(&doc.stored_path), "{note}");
        }
        assert_eq!(app.files().len(), 2);
        assert_eq!(fs::read_to_string(target).unwrap(), "somebody's own");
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
    fn report_files_that_stay_are_said() {
        let app = app();
        let [with, without] = ["one", "two"].map(|content| app.upload(content).unwrap());
        let conn = app.db.conn.lock().unwrap();
        crate::db::reports::insert(&conn, &with.id, "full_analysis", "It quotes the contract.", "text").unwrap();
        assert_eq!(delete(&conn, &without.id).unwrap(), None);
        fs::remove_file(&with.stored_path).unwrap();
        let note = delete(&conn, &with.id).unwrap().unwrap();
        assert!(note.contains("not found") && note.ends_with(". The text files of its reports may still be in the folder /app/reports"), "{note}");
    }

    #[test]
    fn an_empty_stored_path_is_deleted_with_no_missing_file() {
        let app = app();
        let conn = app.db.conn.lock().unwrap();
        let doc = old_row(&conn, Path::new(""));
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
}
