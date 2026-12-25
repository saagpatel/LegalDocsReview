use std::path::Path;

use tauri::State;

use crate::db::{wipe_deleted, Database};
use crate::db::documents::{self, Document, DocumentStats};
use crate::db::pages;
use crate::documents::{pdf, store};
use crate::error::{AppError, AppResult};

#[tauri::command]
pub async fn upload_document(
    db: State<'_, Database>,
    file_path: String,
    contract_type: String,
) -> AppResult<Document> {
    store::upload(&db, Path::new(&file_path), db.folder(), contract_type)
}

/// Read a document's PDF and store its text, real page count, status and pages together. The
/// database lock is not held while the PDF is read. A PDF that cannot be read ends as status "error"
/// with a clear message, and so does a file that is not the one that was uploaded: its text would
/// look like that of this contract.
pub async fn extract_text_for(db: &Database, document_id: &str) -> AppResult<Document> {
    let doc = documents::get_by_id(&db.conn.lock().expect("db lock poisoned"), document_id)?;

    let result = match store::pdf_of(db, &doc) {
        Ok(pdf) => pdf::read_blocking(pdf).await,
        Err(e) => Err(e),
    };

    let conn = db.conn.lock().expect("db lock poisoned");
    // Another reading may have given the text meanwhile, and an analysis may have followed it.
    let doc = documents::get_by_id(&conn, document_id)?;
    if doc.raw_text.is_some() {
        return Ok(doc);
    }
    match result {
        Ok(extraction) => {
            pages::store_extraction(&conn, document_id, &extraction.text, extraction.page_count, &extraction.pages)?;
        }
        Err(e) => {
            documents::update_status(&conn, document_id, status_after(&e), Some(&e.to_string()))?;
            return Err(e);
        }
    }

    documents::get_by_id(&conn, document_id)
}

/// After a fault that may pass, the document stays "pending", so the next opening tries again. Not
/// after a reading that took too long: the page that opens after an upload would wait as long again.
fn status_after(error: &AppError) -> &'static str {
    if matches!(error, AppError::Io(_)) && !pdf::helper::was_too_slow(error) { "pending" } else { "error" }
}

/// Open a document. One saved by an older build gets its pages now, but a failure to fill them in
/// is logged (the kind of error and the document id, never the file path) and never stops the
/// document from opening. One that was never read to the end, because the app was closed meanwhile or
/// the fault may pass, is read now.
pub async fn open_document(db: &Database, document_id: &str) -> AppResult<Document> {
    let doc = documents::get_by_id(&db.conn.lock().expect("db lock poisoned"), document_id)?;
    if doc.raw_text.is_none() && doc.processing_status == "pending" {
        if let Err(e) = extract_text_for(db, document_id).await {
            log::warn!("document {document_id}: still without text ({})", pages::error_kind(&e));
        }
    }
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

#[tauri::command]
pub async fn delete_document(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Option<String>> {
    delete_with_its_pdf(&db, &document_id)
}

/// The database comes first: when its delete fails, the document is still there with its PDF. Cleaning up
/// comes last, because it can take many seconds. Returns what the person has to know when something stays.
fn delete_with_its_pdf(db: &Database, document_id: &str) -> AppResult<Option<String>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let doc = documents::get_by_id(&conn, document_id)?;
    let tx = conn.unchecked_transaction()?;
    documents::delete(&tx, document_id)?;
    tx.commit()?;
    let pdf = store::remove(db.folder(), &doc);
    let text = wipe_deleted(&conn);
    let notes: Vec<_> = [pdf, text].into_iter().flatten().collect();
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

#[tauri::command]
pub async fn get_document_stats(db: State<'_, Database>) -> AppResult<DocumentStats> {
    let conn = db.conn.lock().expect("db lock poisoned");
    documents::get_stats(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::documents::CreateDocument;
    use crate::documents::compute_file_hash;
    use crate::testsupport::pdfgen::{build_pdf, build_pdf_compact};
    use std::time::Duration;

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
            file_size: std::fs::metadata(path).unwrap().len() as i64,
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
    fn a_pdf_that_is_not_the_uploaded_one_gives_no_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("Mine", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let [changed, moved, no_hash] = [0, 1, 2].map(|_| add_document(&db, &path));
        std::fs::write(&path, build_pdf(&[lines("Another", 2)])).unwrap();
        let elsewhere = dir.path().join("elsewhere.pdf");
        std::fs::write(&elsewhere, build_pdf(&[lines("Another", 3)])).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute("UPDATE documents SET stored_path = ?1 WHERE id = ?2", [elsewhere.to_str().unwrap(), &moved]).unwrap();
            // No version has stored such a row, but nobody could tell what its file is.
            conn.execute("UPDATE documents SET file_hash = '' WHERE id = ?1", [&no_hash]).unwrap();
        }
        for id in [changed, moved, no_hash] {
            let error = tauri::async_runtime::block_on(extract_text_for(&db, &id)).unwrap_err().to_string();
            assert!(error.contains("not the one that was uploaded"), "{error}");
            let conn = db.conn.lock().unwrap();
            let doc = documents::get_by_id(&conn, &id).unwrap();
            assert_eq!((doc.processing_status.as_str(), doc.raw_text), ("error", None));
            assert!(pages::list(&conn, &id).unwrap().is_empty());
        }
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
    fn a_second_reading_changes_nothing_however_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        let read = || tauri::async_runtime::block_on(extract_text_for(&db, &id));
        read().unwrap();
        documents::update_status(&db.conn.lock().unwrap(), &id, "analyzed", Some("a message")).unwrap();
        for file_is_there in [true, false] {
            if !file_is_there {
                std::fs::remove_file(&path).unwrap();
            }
            let doc = read().unwrap();
            assert_eq!((doc.processing_status.as_str(), doc.error_message.as_deref()), ("analyzed", Some("a message")));
            assert!(doc.raw_text.unwrap().contains("A line 1"));
        }
    }

    #[test]
    fn a_reading_that_took_too_long_ends_as_an_error_and_other_faults_do_not() {
        use std::io::{Error, ErrorKind};
        assert_eq!(status_after(&Error::new(ErrorKind::TimedOut, "ended by the app").into()), "error");
        // A disk in the network can say so too.
        #[cfg(unix)]
        assert_eq!(status_after(&Error::from_raw_os_error(libc::ETIMEDOUT).into()), "pending");
        assert_eq!(status_after(&Error::other("the app was replaced").into()), "pending");
        assert_eq!(status_after(&AppError::PdfExtraction("no text".into())), "error");
    }

    #[cfg(unix)]
    #[test]
    fn after_a_fault_that_may_pass_the_next_opening_reads_the_document() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: it only gives a number. Root may read everything, so there is no such fault.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let id = add_document(&db, &path);
        let open = || tauri::async_runtime::block_on(open_document(&db, &id)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let doc = open();
        assert_eq!((doc.processing_status.as_str(), doc.raw_text), ("pending", None));
        assert!(doc.error_message.unwrap().contains("ermission denied"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let doc = open();
        assert_eq!((doc.processing_status.as_str(), doc.error_message), ("extracted", None));
        assert!(doc.raw_text.unwrap().contains("A line 1"));
    }

    #[test]
    fn opening_a_document_that_was_never_read_reads_it_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.pdf");
        std::fs::write(&path, build_pdf(&[lines("A", 2)])).unwrap();
        let db = Database::in_memory().unwrap();
        let [good, gone] = [0, 1].map(|_| add_document(&db, &path));
        let open = |id: &str| tauri::async_runtime::block_on(open_document(&db, id)).unwrap();
        assert!(open(&good).raw_text.unwrap().contains("A line 1"));
        let kept = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let doc = open(&gone);
        assert_eq!(doc.processing_status, "error");
        assert!(doc.error_message.unwrap().contains("is gone"));
        // That is an answer. It is not tried again at every opening.
        std::fs::write(&path, kept).unwrap();
        assert!(open(&gone).raw_text.is_none());
    }

    /// A data folder at this path with one uploaded document that has its text.
    fn installation(folder: &Path) -> (Database, Document) {
        let source = folder.with_extension("source.pdf");
        std::fs::write(&source, build_pdf(&[lines("A", 2)])).unwrap();
        let db = crate::only_one::open(folder).unwrap();
        let doc = store::upload(&db, &source, db.folder(), "lease".into()).unwrap();
        let doc = tauri::async_runtime::block_on(extract_text_for(&db, &doc.id)).unwrap();
        (db, doc)
    }

    #[test]
    fn a_document_that_cannot_be_deleted_keeps_its_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let (db, doc) = installation(&dir.path().join("data"));
        let sql = |sql: &str| db.conn.lock().unwrap().execute_batch(sql).unwrap();
        sql("CREATE TRIGGER no BEFORE DELETE ON documents BEGIN SELECT RAISE(ABORT, 'disk full'); END;");
        assert!(delete_with_its_pdf(&db, &doc.id).unwrap_err().to_string().contains("disk full"));
        assert!(Path::new(&doc.stored_path).exists());
        documents::get_by_id(&db.conn.lock().unwrap(), &doc.id).unwrap();
        sql("DROP TRIGGER no;");
        assert_eq!(delete_with_its_pdf(&db, &doc.id).unwrap(), None);
        assert!(!Path::new(&doc.stored_path).exists() && documents::get_by_id(&db.conn.lock().unwrap(), &doc.id).is_err());
    }

    #[test]
    fn the_pdf_is_gone_before_the_database_is_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        let (db, doc) = installation(&folder);
        db.conn.lock().unwrap().busy_timeout(Duration::from_secs(60)).unwrap();
        // Cleaning up waits for this reader.
        let database = folder.join("legal_docs_review.db");
        let other = rusqlite::Connection::open(&database).unwrap();
        other.execute_batch("BEGIN; SELECT COUNT(*) FROM documents;").unwrap();
        std::thread::scope(|scope| {
            let delete = scope.spawn(|| delete_with_its_pdf(&db, &doc.id));
            let path = Path::new(&doc.stored_path);
            let started = std::time::Instant::now();
            while path.exists() && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let (is_gone, is_done) = (!path.exists(), delete.is_finished());
            other.execute_batch("COMMIT").unwrap();
            assert_eq!(delete.join().unwrap().unwrap(), None);
            assert!(is_gone && !is_done);
        });
        for file in [database, folder.join("legal_docs_review.db-wal")] {
            let content = std::fs::read(&file).unwrap();
            assert!(!content.windows(8).any(|w| w == b"A line 1"), "{file:?}");
        }
    }

    /// As an earlier version stored it: under another name, and with this path in the row.
    #[cfg(unix)]
    fn stored_by_an_earlier_version(db: &Database, doc: &Document, folder: &Path) -> std::path::PathBuf {
        let old = folder.join("documents/3f1c9ab0_Lease.pdf");
        std::fs::rename(&doc.stored_path, &old).unwrap();
        db.conn.lock().unwrap().execute("UPDATE documents SET stored_path = ?1", [old.to_str().unwrap()]).unwrap();
        old
    }

    /// Rows of earlier versions hold the path as it was given, which can be a link.
    #[cfg(unix)]
    #[test]
    fn a_delete_takes_no_pdf_of_a_copy_that_the_stored_path_leads_to_now() {
        use std::os::unix::fs::symlink;
        for by_link in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let [first, copy, away, link] = ["first", "copy", "away", "link"].map(|name| dir.path().join(name));
            std::fs::create_dir(&first).unwrap();
            symlink(&first, &link).unwrap();
            let (db, doc) = installation(&link);
            let stored = if by_link { stored_by_an_earlier_version(&db, &doc, &link) } else { doc.stored_path.clone().into() };
            let pdf = Path::new("documents").join(stored.file_name().unwrap());
            std::fs::create_dir_all(copy.join("documents")).unwrap();
            std::fs::copy(first.join(&pdf), copy.join(&pdf)).unwrap();
            let (own, other) = if by_link {
                std::fs::remove_file(&link).unwrap();
                symlink(&copy, &link).unwrap();
                (&first, &copy)
            } else {
                std::fs::rename(&first, &away).unwrap();
                std::fs::rename(&copy, &first).unwrap();
                (&away, &first)
            };
            assert_eq!(delete_with_its_pdf(&db, &doc.id).unwrap(), None);
            assert_eq!((own.join(&pdf).exists(), other.join(&pdf).exists()), (false, true), "by link: {by_link}");
        }
    }

    /// The row holds the path of the upload, and that is an old one, or one of the first installation.
    #[cfg(unix)]
    #[test]
    fn a_folder_with_another_path_loses_its_own_pdf_and_no_other() {
        for case in ["renamed", "linked and moved", "copied", "copied without its files"] {
            let dir = tempfile::tempdir().unwrap();
            let [first, other, link] = ["first", "other", "link"].map(|name| dir.path().join(name));
            std::fs::create_dir(&first).unwrap();
            std::os::unix::fs::symlink(if case == "linked and moved" { &first } else { &other }, &link).unwrap();
            let (db, doc) = installation(if case == "linked and moved" { &link } else { &first });
            drop(db);
            let pdf = Path::new("documents").join(format!("{}.pdf", doc.id));
            if case.starts_with("copied") {
                std::fs::create_dir_all(other.join("documents")).unwrap();
                std::fs::copy(first.join("legal_docs_review.db"), other.join("legal_docs_review.db")).unwrap();
                if case == "copied" {
                    std::fs::copy(first.join(&pdf), other.join(&pdf)).unwrap();
                }
            } else {
                std::fs::rename(&first, &other).unwrap();
                std::fs::remove_file(&link).unwrap();
                std::os::unix::fs::symlink(&other, &link).unwrap();
            }
            let db = crate::only_one::open(&link).unwrap();
            let says = (case == "copied without its files")
                .then(|| format!("Its PDF could not be removed: {} (the path is not one that this app gives its files).", doc.stored_path));
            assert_eq!(delete_with_its_pdf(&db, &doc.id).unwrap(), says, "{case}");
            assert_eq!((other.join(&pdf).exists(), first.join(&pdf).exists()), (false, case.starts_with("copied")), "{case}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_pdf_of_an_earlier_version_under_the_old_name_of_the_data_folder_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let [old, new] = ["old", "new"].map(|name| dir.path().join(name));
        let (db, doc) = installation(&old);
        let stored = stored_by_an_earlier_version(&db, &doc, &old);
        drop(db);
        std::fs::rename(&old, &new).unwrap();
        let db = crate::only_one::open(&new).unwrap();
        let here = new.canonicalize().unwrap().join("documents");
        let note = delete_with_its_pdf(&db, &doc.id).unwrap().unwrap();
        assert_eq!(note, format!("Its PDF was not there: {}. A PDF of that name is still in {}.", stored.display(), here.display()));
        assert!(here.join(stored.file_name().unwrap()).exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_message_says_what_is_at_the_stored_path_and_in_the_own_folder() {
        for (is_stored, own) in [(false, "file"), (false, "link"), (false, ""), (true, "file"), (true, "")] {
            let dir = tempfile::tempdir().unwrap();
            let (db, doc) = installation(&dir.path().join("data"));
            let other = dir.path().join("lease.pdf");
            let here = dir.path().canonicalize().unwrap().join("data/documents");
            // The row is one of an earlier version, so there is no file with its id.
            let away = dir.path().join("away.pdf");
            std::fs::rename(&doc.stored_path, &away).unwrap();
            if is_stored {
                std::fs::write(&other, "").unwrap();
            }
            match own {
                "file" => std::fs::write(here.join("lease.pdf"), "").unwrap(),
                "link" => std::os::unix::fs::symlink(&away, here.join("lease.pdf")).unwrap(),
                _ => {}
            }
            let stored = other.to_str().unwrap();
            db.conn.lock().unwrap().execute("UPDATE documents SET stored_path = ?1", [stored]).unwrap();
            let mut says = match is_stored {
                true => format!("Its PDF could not be removed: {stored} (the path is not one that this app gives its files)."),
                false => format!("Its PDF was not there: {stored}."),
            };
            if own == "file" {
                says += &format!(" A PDF of that name is still in {}.", here.display());
            }
            assert_eq!(delete_with_its_pdf(&db, &doc.id).unwrap(), Some(says));
            assert_eq!((other.exists(), here.join("lease.pdf").exists()), (is_stored, !own.is_empty()));
        }
    }

    /// Most of them name the very same file to a `Path`, and some of them to the disk too.
    #[cfg(unix)]
    #[test]
    fn only_a_pdf_at_exactly_the_own_path_is_removed() {
        for (own, other) in [
            (".pdf", ".pdf/"),
            (".pdf", ".pdf/."),
            ("/documents/", "/documents//"),
            ("/documents/", "/documents/./"),
            ("/documents/", "//documents/"),
            ("/documents/", "/documents/../documents/"),
            ("/data/", "/DATA/"),
            ("/documents/", "/Documents/"),
            ("/documents/", "/documents/more/"),
            ("", ""),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (db, doc) = installation(&dir.path().join("data"));
            let exact = stored_by_an_earlier_version(&db, &doc, &dir.path().join("data"));
            let stored = exact.to_str().unwrap().replace(own, other);
            db.conn.lock().unwrap().execute("UPDATE documents SET stored_path = ?1", [&stored]).unwrap();
            let note = delete_with_its_pdf(&db, &doc.id).unwrap();
            let is_exact = stored == exact.to_str().unwrap();
            assert_eq!(exact.exists(), !is_exact, "{stored}");
            assert_eq!(note.is_some_and(|note| note.contains(&stored) && note.contains("A PDF of that name is still in")), !is_exact, "{stored}");
        }
        let dir = tempfile::tempdir().unwrap();
        let (db, _) = installation(&dir.path().join("data"));
        for name in ["", ".", "..", "nul\0.pdf"] {
            let stored = format!("{}/data/documents/{name}", dir.path().display());
            let refused = db.folder().remove("documents", Path::new(&stored)).unwrap_err();
            assert_ne!(refused.kind(), std::io::ErrorKind::NotFound, "{stored}");
        }
    }

    /// The folder `documents`, or the file in it.
    #[cfg(unix)]
    #[test]
    fn a_link_on_the_way_to_the_pdf_is_not_followed() {
        for link in ["documents", "file"] {
            let dir = tempfile::tempdir().unwrap();
            let (db, doc) = installation(&dir.path().join("data"));
            let own = match link {
                "file" => Path::new(&doc.stored_path),
                _ => Path::new(&doc.stored_path).parent().unwrap(),
            };
            let outside = dir.path().join("outside");
            std::fs::rename(own, &outside).unwrap();
            std::os::unix::fs::symlink(&outside, own).unwrap();
            let note = delete_with_its_pdf(&db, &doc.id).unwrap().unwrap();
            assert!(note.contains(&doc.stored_path) && note.contains("link"), "{note}");
            assert!(Path::new(&doc.stored_path).exists(), "{link}");
        }
    }

    #[test]
    fn a_pdf_that_cannot_be_removed_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let (db, doc) = installation(&dir.path().join("data"));
        // A folder in its place cannot be removed as a file.
        std::fs::remove_file(&doc.stored_path).unwrap();
        std::fs::create_dir(&doc.stored_path).unwrap();
        let note = delete_with_its_pdf(&db, &doc.id).unwrap().unwrap();
        assert!(note.starts_with(&format!("Its PDF could not be removed: {} (", doc.stored_path)), "{note}");
        assert!(documents::get_by_id(&db.conn.lock().unwrap(), &doc.id).is_err());
        // The path leads to another folder by then.
        #[cfg(unix)]
        {
            std::fs::rename(dir.path().join("data"), dir.path().join("away")).unwrap();
            let says = store::remove(db.folder(), &doc).unwrap();
            assert!(!says.contains(&doc.stored_path) && says.contains(".pdf in the data folder of this app"), "{says}");
        }
    }

    #[test]
    fn a_pdf_that_is_not_there_is_not_mentioned() {
        let dir = tempfile::tempdir().unwrap();
        let (db, doc) = installation(&dir.path().join("data"));
        std::fs::remove_file(&doc.stored_path).unwrap();
        assert_eq!(delete_with_its_pdf(&db, &doc.id).unwrap(), None);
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
}
