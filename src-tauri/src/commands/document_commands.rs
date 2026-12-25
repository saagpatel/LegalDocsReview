use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tauri::{Manager, State};

use super::report_commands::{export_path, reports_dir};
use crate::db::{empty_log, Database};
use crate::db::documents::{self, CreateDocument, Document, DocumentStats};
use crate::db::{pages, reports};
use crate::documents::{compute_file_hash, get_file_size};
use crate::documents::pdf;
use crate::error::AppResult;

pub(crate) fn docs_dir(app_handle: &tauri::AppHandle) -> PathBuf {
    app_handle.path().app_data_dir().expect("failed to get app data dir").join("documents")
}

const UNFINISHED: &str = "part";

/// Copies a file under a name of its own first, so that a copy that fails never cuts short the
/// stored file that another document already uses. Only the content is copied: Finder's lock on the
/// original would make the copy one that cannot be renamed or deleted.
fn copy_aside(source: &Path, docs_dir: &Path) -> AppResult<PathBuf> {
    let aside = docs_dir.join(format!("{}.{UNFINISHED}", uuid::Uuid::new_v4()));
    let copied = File::open(source).and_then(|mut from| std::io::copy(&mut from, &mut File::create_new(&aside)?));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&aside);
        return Err(e.into());
    }
    Ok(aside)
}

/// Removes copies that were not finished when the app stopped.
pub(crate) fn remove_unfinished(docs_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(docs_dir) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        let is_ours = path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| uuid::Uuid::parse_str(s).is_ok());
        if is_ours && path.extension().is_some_and(|e| e == UNFINISHED) {
            if let Err(e) = std::fs::remove_file(&path) {
                log::warn!("start-up: an unfinished copy was not removed: {e}");
            }
        }
    }
}

/// Runs a change to the app's own copy of a contract. If it is refused, Finder's lock may be on the
/// copy, because earlier versions copied it along: then the lock is taken off and it is tried again.
fn unlocking(copy: &Path, change: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    match change() {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            take_lock_off(copy);
            change()
        }
        other => other,
    }
}

/// Takes off only the lock a person can set in Finder, and leaves every other flag as it is. It works
/// on the opened file and never through a link: a file behind one is not the app's own.
#[cfg(target_os = "macos")]
fn take_lock_off(copy: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let Ok(file) = File::options().read(true).custom_flags(flags).open(copy) else { return };
    let Ok(meta) = file.metadata() else { return };
    if meta.is_file() && meta.st_flags() & libc::UF_IMMUTABLE != 0 {
        // SAFETY: `file` stays open through the call, so its number stands for this file.
        unsafe { libc::fchflags(file.as_raw_fd(), meta.st_flags() & !libc::UF_IMMUTABLE) };
    }
}

#[cfg(not(target_os = "macos"))]
fn take_lock_off(_copy: &Path) {}

#[tauri::command]
pub async fn upload_document(
    db: State<'_, Database>,
    file_path: String,
    contract_type: String,
    app_handle: tauri::AppHandle,
) -> AppResult<Document> {
    let source = PathBuf::from(&file_path);

    let filename = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown.pdf".to_string());

    let file_hash = compute_file_hash(&source)?;
    let file_size = get_file_size(&source)?;

    // Store document in app data directory
    let docs_dir = docs_dir(&app_handle);
    std::fs::create_dir_all(&docs_dir)?;

    let stored_name = format!("{}_{}", &file_hash[..8], filename);
    let stored_path = docs_dir.join(&stored_name);
    let aside = copy_aside(&source, &docs_dir)?;

    // Locked before the file gets its name, so that a delete never sees it without its document.
    let conn = db.conn.lock().expect("db lock poisoned");
    if let Err(e) = unlocking(&stored_path, || std::fs::rename(&aside, &stored_path)) {
        let _ = std::fs::remove_file(&aside);
        return Err(e.into());
    }
    let inserted = documents::insert(
        &conn,
        &CreateDocument {
            filename,
            original_path: file_path,
            stored_path: stored_path.to_string_lossy().to_string(),
            file_hash,
            file_size,
            contract_type,
        },
    );
    if inserted.is_err() && !is_used_by_another(&conn, "", &stored_path, &docs_dir)? {
        let _ = std::fs::remove_file(&stored_path);
    }
    inserted
}

/// Read a document's PDF and store its text, real page count, status and pages together. The
/// database lock is not held while the PDF is read. A PDF that makes the PDF library panic ends as
/// status "error" with a clear message; the read runs on a blocking thread. (A file that makes the
/// library recurse until the process aborts, or never finishes, is not covered.)
pub async fn extract_text_for(db: &Database, document_id: &str) -> AppResult<Document> {
    let stored_path = {
        let conn = db.conn.lock().expect("db lock poisoned");
        documents::get_by_id(&conn, document_id)?.stored_path
    };

    let result = pdf::read_blocking(PathBuf::from(&stored_path)).await;

    let conn = db.conn.lock().expect("db lock poisoned");
    match result {
        Ok(extraction) => {
            pages::store_extraction(&conn, document_id, &extraction.text, extraction.page_count, &extraction.pages)?;
        }
        Err(e) => {
            documents::update_status(&conn, document_id, "error", Some(&e.to_string()))?;
            return Err(e);
        }
    }

    documents::get_by_id(&conn, document_id)
}

/// Open a document. One saved by an older build gets its pages now, but a failure to fill them in
/// is logged (the kind of error and the document id, never the file path) and never stops the
/// document from opening.
pub async fn open_document(db: &Database, document_id: &str) -> AppResult<Document> {
    if let Err(e) = pages::ensure(db, document_id).await {
        log::warn!("pages: document {document_id}: not stored ({})", pages::error_kind(&e));
    }
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::get_by_id(&conn, document_id)
}

/// The stored pages, and when there are none, why (so the screen can say so instead of showing nothing).
pub async fn document_pages(db: &Database, document_id: &str) -> AppResult<pages::PageSet> {
    pages::ensure(db, document_id).await
}

#[tauri::command]
pub async fn extract_document_text(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Document> {
    extract_text_for(&db, &document_id).await
}

#[tauri::command]
pub async fn get_document(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Document> {
    open_document(&db, &document_id).await
}

#[tauri::command]
pub async fn get_document_pages(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<pages::PageSet> {
    document_pages(&db, &document_id).await
}

#[tauri::command]
pub async fn list_documents(db: State<'_, Database>) -> AppResult<Vec<Document>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::list_all(&conn)
}

/// True when another document uses the same stored copy, so that it stays after a delete.
#[tauri::command]
pub async fn is_copy_shared(db: State<'_, Database>, document_id: String, app_handle: tauri::AppHandle) -> AppResult<bool> {
    let conn = db.conn.lock().expect("db lock poisoned");
    is_shared(&conn, &document_id, &docs_dir(&app_handle))
}

/// Returns the path of a stored file that was left, because it is not in the app's folder or that
/// folder cannot be reached.
#[tauri::command]
pub async fn delete_document(
    db: State<'_, Database>,
    document_id: String,
    app_handle: tauri::AppHandle,
) -> AppResult<Option<String>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    delete_with_files(&conn, &document_id, &docs_dir(&app_handle), &reports_dir(&app_handle))
}

/// Deletes a document, everything read from it and its files. The rows only go for good once the files
/// are gone, so a document whose file cannot be removed stays in the list and can be deleted again.
fn delete_with_files(conn: &Connection, id: &str, docs_dir: &Path, reports_dir: &Path) -> AppResult<Option<String>> {
    let tx = conn.unchecked_transaction()?;
    let stored = PathBuf::from(documents::get_by_id(&tx, id)?.stored_path);
    let report_files: Vec<PathBuf> =
        reports::list_by_document(&tx, id)?.iter().map(|r| export_path(reports_dir, &r.id)).collect();
    let copy = own_copy(&stored, docs_dir)?;
    let shared = is_shared(&tx, id, docs_dir)?;
    documents::delete(&tx, id)?;
    if let (Some(copy), false) = (&copy, shared) {
        unlocking(copy, || remove_if_there(copy)).map_err(|e| kept(format!("its stored file could not be removed: {e}")))?;
    }
    for file in &report_files {
        remove_if_there(file).map_err(|e| {
            let gone = if shared { "" } else { " The contract's stored file is already gone." };
            std::io::Error::other(format!(
                "A report file could not be removed: {e}.{gone} The document stays in the list, so that you can delete it again."
            ))
        })?;
    }
    tx.commit()?;
    empty_log(conn);
    // The app's folder can be a link to a disk that is not there. Then nobody can look at the file.
    let out_of_reach = !is_missing(docs_dir) && std::fs::canonicalize(docs_dir).is_err();
    let left = copy.is_none() && (out_of_reach || !is_missing(&stored));
    Ok(left.then(|| stored.to_string_lossy().to_string()))
}

fn kept(why: String) -> std::io::Error {
    std::io::Error::other(format!("The document was kept, because {why}"))
}

/// Only a file that is not there counts as removed already. One that cannot be looked at does not.
fn remove_if_there(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn is_missing(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Where the app's own copy is. The database can come from another home folder, so a path that does
/// not lead to today's folder is looked up there by its name. `None` means the app has no copy: a
/// file anywhere else is not the app's to remove.
fn own_copy(stored: &Path, docs_dir: &Path) -> AppResult<Option<PathBuf>> {
    let folder = stored.parent().and_then(|p| std::fs::canonicalize(p).ok());
    if folder.is_some() && folder == std::fs::canonicalize(docs_dir).ok() {
        return Ok(Some(stored.to_path_buf()));
    }
    let Some(name) = stored.file_name() else { return Ok(None) };
    let moved = docs_dir.join(name);
    match std::fs::symlink_metadata(&moved) {
        Ok(_) => Ok(Some(moved)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(kept(format!("the app's folder could not be read: {e}")).into()),
    }
}

fn is_shared(conn: &Connection, id: &str, docs_dir: &Path) -> AppResult<bool> {
    let stored = documents::get_by_id(conn, id)?.stored_path;
    match own_copy(Path::new(&stored), docs_dir)? {
        Some(copy) => is_used_by_another(conn, id, &copy, docs_dir),
        None => Ok(false),
    }
}

/// Uploading a file twice makes two documents with one stored copy between them. The disk decides
/// what is one file, because on a Mac `Lease.pdf` and `lease.pdf` are.
fn is_used_by_another(conn: &Connection, id: &str, copy: &Path, docs_dir: &Path) -> AppResult<bool> {
    let real = std::fs::canonicalize(copy).ok();
    for other in documents::other_stored_paths(conn, id)? {
        let Some(other) = own_copy(Path::new(&other), docs_dir)? else { continue };
        if other == copy || (real.is_some() && std::fs::canonicalize(&other).ok() == real) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[tauri::command]
pub async fn get_document_stats(db: State<'_, Database>) -> AppResult<DocumentStats> {
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::get_stats(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::pdfgen::{build_pdf, build_pdf_compact};

    fn lines(p: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{p} line {i}")).collect()
    }

    fn add_document(db: &Database, path: &std::path::Path) -> String {
        let hash = compute_file_hash(path).unwrap();
        let conn = db.conn.lock().unwrap();
        documents::insert(&conn, &CreateDocument {
            filename: "a.pdf".into(),
            original_path: "/x/a.pdf".into(),
            stored_path: path.to_string_lossy().to_string(),
            file_hash: hash,
            file_size: 1,
            contract_type: "lease".into(),
        })
        .unwrap()
        .id
    }

    #[test]
    fn extracting_stores_the_text_the_real_page_count_and_every_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        // Written as /Type/Page with no space: counting that string by hand finds nothing.
        std::fs::write(&path, build_pdf_compact(&[lines("A", 2), lines("B", 2), lines("C", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);

        let doc = tauri::async_runtime::block_on(extract_text_for(&db, &id)).unwrap();

        assert_eq!(doc.processing_status, "extracted");
        assert_eq!(doc.page_count, Some(3));
        assert!(doc.raw_text.unwrap().contains("B line 1"));
        let stored = pages::list(&db.conn.lock().unwrap(), &id).unwrap();
        assert_eq!(stored.len(), 3);
        assert_eq!(stored[2].text, "C line 0\nC line 1");
    }

    #[test]
    fn a_pdf_that_crashes_the_reader_ends_as_an_error_status_and_the_app_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.pdf");
        let mut pdf = build_pdf(&[lines("A", 2)]);
        let at = pdf.windows(15).position(|w| w == b"WinAnsiEncoding").unwrap();
        pdf[at..at + 15].copy_from_slice(b"FooBarBazEncodi");
        std::fs::write(&path, &pdf).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);

        let err = tauri::async_runtime::block_on(extract_text_for(&db, &id)).unwrap_err();
        assert!(err.to_string().contains("crashed"), "{err}");

        let doc = documents::get_by_id(&db.conn.lock().unwrap(), &id).unwrap();
        assert_eq!(doc.processing_status, "error");
        assert!(doc.error_message.unwrap().contains("crashed"));
        assert!(doc.raw_text.is_none());
    }

    #[test]
    fn opening_an_old_document_fills_in_its_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2), lines("B", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        {
            let conn = db.conn.lock().unwrap();
            documents::update_text(&conn, &id, "old text", 9).unwrap();
        }
        let doc = tauri::async_runtime::block_on(open_document(&db, &id)).unwrap();
        assert_eq!(doc.page_count, Some(2));
        assert_eq!(tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap().missing, None);
        assert_eq!(tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap().pages.len(), 2);
    }

    #[test]
    fn opening_a_document_still_works_when_only_the_page_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        {
            let conn = db.conn.lock().unwrap();
            documents::update_text(&conn, &id, "old text", 1).unwrap();
            conn.execute_batch("CREATE TRIGGER no_pages BEFORE INSERT ON document_pages BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
        }
        let doc = tauri::async_runtime::block_on(open_document(&db, &id)).expect("the document still opens");
        assert_eq!(doc.id, id);
        assert!(tauri::async_runtime::block_on(document_pages(&db, &id)).is_err(), "asking for the pages directly still reports the failure");
    }

    #[test]
    fn the_pages_command_says_why_when_there_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        // No text yet: pending, not "no pages" without a word.
        let set = tauri::async_runtime::block_on(document_pages(&db, &id)).unwrap();
        assert!(set.pages.is_empty());
        assert_eq!(set.missing, Some(pages::NoPages::Pending));
        assert_eq!(serde_json::to_value(&set).unwrap()["missing"], "pending");
    }

    fn empty() -> (tempfile::TempDir, Database) {
        (tempfile::tempdir().unwrap(), Database::in_memory().unwrap())
    }

    fn store(conn: &Connection, folder: &Path, name: &str) -> Document {
        let stored = folder.join(name);
        std::fs::write(&stored, "a contract").unwrap();
        documents::insert(conn, &CreateDocument {
            filename: name.into(),
            original_path: format!("/elsewhere/{name}"),
            stored_path: stored.to_string_lossy().to_string(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        })
        .unwrap()
    }

    /// Gives a document pages, a clause reading, a risk result and a report with its file.
    fn fill(conn: &Connection, folder: &Path, id: &str) -> PathBuf {
        pages::store_extraction(conn, id, "one two", Some(2), &["one".into(), "two".into()]).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO extractions (id, document_id, ai_provider, contract_type, extracted_data)
                 VALUES ('e-{id}', '{id}', 'ollama', 'lease', '{{}}');
             INSERT INTO risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, ai_provider)
                 VALUES ('r-{id}', '{id}', 'e-{id}', 1, 'low', '[]', 'ollama');
             INSERT INTO page_backfill_failed (document_id) VALUES ('{id}');"
        ))
        .unwrap();
        let report = reports::insert(conn, id, "full_analysis", "text", "text").unwrap();
        let file = export_path(folder, &report.id);
        std::fs::write(&file, "text").unwrap();
        file
    }

    fn count(conn: &Connection, table: &str, condition: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE {condition}");
        conn.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    /// How many rows name this document, for each column in the database that holds a document.
    fn rows_of(conn: &Connection, id: &str) -> Vec<(String, i64)> {
        let sql = "SELECT m.name, f.\"from\" FROM sqlite_master m, pragma_foreign_key_list(m.name) f
             WHERE m.type = 'table' AND f.\"table\" = 'documents'";
        let mut stmt = conn.prepare(sql).unwrap();
        let columns = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
        columns
            .map(|c| c.unwrap())
            .map(|(table, column)| (format!("{table}.{column}"), count(conn, &table, &format!("{column} = '{id}'"))))
            .collect()
    }

    #[test]
    fn deleting_a_document_takes_all_that_belongs_to_it_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        // Opened as the app opens it, because foreign keys only act when they are switched on.
        let db = Database::new(&dir.path().join("test.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let [gone, kept, third] = ["gone.pdf", "kept.pdf", "third.pdf"].map(|n| store(&conn, dir.path(), n));
        let gone_report = fill(&conn, dir.path(), &gone.id);
        let kept_report = fill(&conn, dir.path(), &kept.id);
        for (a, b) in [(&gone.id, &kept.id), (&kept.id, &gone.id), (&kept.id, &third.id)] {
            let sql = "INSERT INTO comparisons (id, document_a_id, document_b_id, comparison_type, differences)
                 VALUES (?1 || ?2, ?1, ?2, 'document', '[]')";
            conn.execute(sql, [a, b]).unwrap();
        }
        let before = rows_of(&conn, &gone.id);
        assert_eq!(before.len(), 7, "a new table with a document in it: fill it in this test");
        assert!(before.iter().all(|(_, n)| *n > 0), "{before:?}");

        delete_with_files(&conn, &gone.id, dir.path(), dir.path()).unwrap();

        assert!(!Path::new(&gone.stored_path).exists() && !gone_report.exists());
        assert!(Path::new(&kept.stored_path).exists() && kept_report.exists());
        assert!(documents::get_by_id(&conn, &gone.id).is_err());
        let after = rows_of(&conn, &gone.id);
        assert!(after.iter().all(|(_, n)| *n == 0), "{after:?}");
        for (table, left) in [("comparisons", 1), ("document_pages", 2), ("reports", 1)] {
            assert_eq!(count(&conn, table, "1"), left, "{table}");
        }
    }

    #[test]
    fn a_stored_copy_stays_until_its_last_document_is_deleted() {
        for second_path in ["same.pdf", "sub/../same.pdf"] {
            let (dir, db) = empty();
            std::fs::create_dir(dir.path().join("sub")).unwrap();
            let conn = db.conn.lock().unwrap();
            let [first, second] = ["same.pdf", second_path].map(|n| store(&conn, dir.path(), n));
            delete_with_files(&conn, &first.id, dir.path(), dir.path()).unwrap();
            assert!(Path::new(&second.stored_path).exists());
            delete_with_files(&conn, &second.id, dir.path(), dir.path()).unwrap();
            assert!(!Path::new(&second.stored_path).exists());
        }
    }

    #[test]
    fn a_document_stays_when_its_file_cannot_be_removed() {
        let (dir, db) = empty();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let report = fill(&conn, dir.path(), &doc.id);
        // A folder in place of the file: removing it as a file fails.
        std::fs::remove_file(&doc.stored_path).unwrap();
        std::fs::create_dir(&doc.stored_path).unwrap();
        let err = delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap_err();
        assert!(err.to_string().contains("The document was kept"), "{err}");
        assert!(documents::get_by_id(&conn, &doc.id).is_ok() && report.exists());
        assert_eq!(pages::list(&conn, &doc.id).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_document_stays_when_its_folder_cannot_be_searched() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, db) = empty();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let allow = |mode| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        allow(0o000);
        // Root may look anywhere, and then the delete simply works.
        let closed = std::fs::metadata(&doc.stored_path).is_err();
        let answer = delete_with_files(&conn, &doc.id, dir.path(), dir.path());
        allow(0o700);
        assert_eq!(answer.is_err(), closed);
        assert_eq!(documents::get_by_id(&conn, &doc.id).is_ok(), closed);
        assert_eq!(Path::new(&doc.stored_path).exists(), closed);
    }

    #[test]
    fn a_file_outside_the_folder_of_the_app_is_left_and_named() {
        let ((dir, db), elsewhere) = (empty(), tempfile::tempdir().unwrap());
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, elsewhere.path(), "a.pdf");
        let left = delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap();
        assert_eq!(left.as_deref(), Some(doc.stored_path.as_str()));
        assert!(Path::new(&doc.stored_path).exists());
        assert!(documents::get_by_id(&conn, &doc.id).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_on_a_disk_that_is_not_there_is_named() {
        let (dir, db) = empty();
        let (disk, docs) = (dir.path().join("disk"), dir.path().join("documents"));
        std::fs::create_dir(&disk).unwrap();
        std::os::unix::fs::symlink(&disk, &docs).unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, &docs, "a.pdf");
        std::fs::rename(&disk, dir.path().join("unplugged")).unwrap();
        let left = delete_with_files(&conn, &doc.id, &docs, dir.path()).unwrap();
        assert_eq!(left, Some(doc.stored_path));
    }

    #[test]
    fn a_copy_that_moved_with_its_home_folder_is_found_and_still_shared() {
        for old_home_is_there in [true, false] {
            let ((new, db), old) = (empty(), tempfile::tempdir().unwrap());
            let conn = db.conn.lock().unwrap();
            let [first, second] = ["a.pdf", "a.pdf"].map(|n| store(&conn, old.path(), n));
            let moved = new.path().join("a.pdf");
            std::fs::copy(&first.stored_path, &moved).unwrap();
            if !old_home_is_there {
                std::fs::remove_dir_all(old.path()).unwrap();
            }
            assert!(is_shared(&conn, &first.id, new.path()).unwrap());
            delete_with_files(&conn, &first.id, new.path(), new.path()).unwrap();
            assert!(!is_shared(&conn, &second.id, new.path()).unwrap());
            assert!(moved.exists(), "the second document still uses it");
            delete_with_files(&conn, &second.id, new.path(), new.path()).unwrap();
            assert!(!moved.exists());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lock_from_finder_stops_neither_a_copy_nor_a_delete() {
        let (dir, db) = empty();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let path = std::ffi::CString::new(doc.stored_path.as_str()).unwrap();
        // SAFETY: `path` ends in a zero byte and lives through the call, which only reads it.
        assert_eq!(unsafe { libc::chflags(path.as_ptr(), libc::UF_IMMUTABLE) }, 0);
        assert!(std::fs::remove_file(&doc.stored_path).is_err());
        let aside = copy_aside(Path::new(&doc.stored_path), dir.path()).unwrap();
        std::fs::remove_file(aside).expect("the copy is not locked");
        delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap();
        assert!(!Path::new(&doc.stored_path).exists());
    }

    #[test]
    fn deleted_text_is_not_left_in_the_database_file_or_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = store(&conn, dir.path(), "a.pdf");
        let secret = "a made-up secret clause ".repeat(500);
        pages::store_extraction(&conn, &doc.id, &secret, Some(1), std::slice::from_ref(&secret)).unwrap();
        let on_disk = || {
            let read = |end: &str| std::fs::read(dir.path().join(format!("test.db{end}"))).unwrap_or_default();
            [read(""), read("-wal")].iter().any(|f| f.windows(14).any(|w| w == b"made-up secret"))
        };
        assert!(on_disk());
        delete_with_files(&conn, &doc.id, dir.path(), dir.path()).unwrap();
        assert!(!on_disk());
    }

    #[test]
    fn a_copy_that_fails_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        assert!(copy_aside(&dir.path().join("missing.pdf"), dir.path()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        // One that was cut off when the app stopped goes at the next start, and nothing else does.
        std::fs::write(dir.path().join("a.part"), "a contract somebody named so").unwrap();
        copy_aside(&dir.path().join("a.part"), dir.path()).unwrap();
        remove_unfinished(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(dir.path().join("a.part").exists());
    }
}
