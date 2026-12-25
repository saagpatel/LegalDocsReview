//! The text files of reports, in the folder `reports`. They quote the contract, so they go with it.

use std::io::{self, ErrorKind, Read};

use rusqlite::Connection;

use super::store::is_uploaded as is_from_the_app;
use crate::data_folder::{DataFolder, OpenFolder};
use crate::error::AppResult;

pub const REPORTS: &str = "reports";

/// The report files of one document.
pub struct ReportFiles {
    /// Their names, and what the app has written into them.
    own: Vec<(String, String)>,
    /// Files with the short name of earlier versions that a report of another document has as well.
    shared: Vec<String>,
}

/// Which files belong to the reports of a document. To be asked before its rows are deleted, in the same
/// transaction.
pub fn of_document(conn: &Connection, document_id: &str) -> AppResult<ReportFiles> {
    let mut found = conn.prepare(
        "SELECT id, content, EXISTS (SELECT 1 FROM reports other
             WHERE other.document_id <> mine.document_id AND substr(other.id, 1, 8) = substr(mine.id, 1, 8))
         FROM reports mine WHERE document_id = ?1",
    )?;
    let rows = found.query_map([document_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, bool>(2)?)))?;
    let mut files = ReportFiles { own: Vec::new(), shared: Vec::new() };
    for row in rows {
        let (id, content, shares_its_beginning) = row?;
        // Any other id could lead out of the folder.
        if !is_from_the_app(&id) {
            continue;
        }
        // Earlier versions named the file after the first eight characters of the id.
        let short = format!("report_{}.txt", &id[..8]);
        if shares_its_beginning { files.shared.push(short) } else { files.own.push((short, content.clone())) }
        files.own.push((format!("report_{id}.txt"), content));
    }
    Ok(files)
}

/// Whether a file still holds what the app has written. No more than that is read.
fn is_unchanged(folder: &OpenFolder, name: &str, content: &str) -> io::Result<bool> {
    let file = folder.open(name)?;
    let size = content.len() as u64;
    if file.metadata()?.len() != size {
        return Ok(false);
    }
    let mut found = Vec::new();
    file.take(size).read_to_end(&mut found)?;
    Ok(found == content.as_bytes())
}

impl ReportFiles {
    /// Removes the files from the open data folder, but only those that are as the app wrote them.
    /// Returns a sentence about each one that is still there. One that is not there is not said,
    /// because a person may have moved it.
    pub fn remove(self, data: &DataFolder) -> Vec<String> {
        if self.own.is_empty() {
            return Vec::new();
        }
        let path = data.path.join(REPORTS);
        let folder = match data.folder(REPORTS) {
            Ok(folder) => folder,
            Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(e) => return vec![format!("The text files of its reports could not be removed ({e}). They were stored in {}", path.display())],
        };
        let is_gone = |result: &io::Result<()>| matches!(result, Err(e) if e.kind() == ErrorKind::NotFound);
        let kept = self.shared.iter().filter(|name| !is_gone(&folder.open(name).map(drop))).map(|name| {
            format!("A report file was kept, because a report of another document has the same name: {}", path.join(name).display())
        });
        let own = self.own.iter().filter_map(|(name, content)| match is_unchanged(&folder, name, content) {
            Ok(false) => Some(format!("A report file was kept, because it was changed: {}", path.join(name).display())),
            is_ours => match is_ours.and_then(|_| folder.remove(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => Some(format!("A report file could not be removed ({e}). It was stored as {}", path.join(name).display())),
                _ => None,
            },
        });
        own.chain(kept).collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::db::{documents, Database};
    use crate::documents::store;
    use std::fs;
    use std::path::Path;

    fn document(conn: &Connection, id: &str) {
        let new = documents::CreateDocument {
            filename: "a.pdf".into(),
            original_path: "/x/a.pdf".into(),
            stored_path: String::new(),
            file_hash: "h".into(),
            file_size: 1,
            contract_type: "lease".into(),
        };
        documents::insert_as(conn, id, &new).unwrap();
    }

    /// Two documents. The first one has reports with these ids.
    fn with_reports(ids: &[&str]) -> (Database, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::new(&dir.path().join("legal_docs_review.db")).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            for id in ["a", "b"] {
                document(&conn, id);
            }
            for id in ids {
                report(&conn, "a", id);
            }
        }
        fs::create_dir(dir.path().join(REPORTS)).unwrap();
        (db, dir)
    }

    fn report(conn: &Connection, document: &str, id: &str) {
        conn.execute("INSERT INTO reports (id, document_id, report_type, content) VALUES (?1, ?2, 'full_analysis', 'text')", [id, document]).unwrap();
    }

    fn delete(conn: &Connection, dir: &Path, id: &str) -> Option<String> {
        store::forget(conn, id, &DataFolder::open(dir).unwrap()).unwrap().clean_up()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir.join(REPORTS)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// An id as the app gives them, with this beginning and this end.
    fn id(start: char, end: char) -> String {
        format!("{}-0000-4000-8000-00000000000{end}", String::from(start).repeat(8))
    }

    fn write(dir: &Path, name: &str, content: &str) -> std::path::PathBuf {
        let file = dir.join(REPORTS).join(format!("report_{name}.txt"));
        fs::write(&file, content).unwrap();
        file
    }

    #[test]
    fn the_report_files_of_a_document_go_with_it_and_no_others() {
        let [new, old, shared, gone] = [id('1', 'a'), id('2', 'a'), id('3', 'a'), id('5', 'a')];
        let (db, dir) = with_reports(&[&new, &old, &shared, &gone]);
        let conn = db.conn.lock().unwrap();
        let other = id('4', 'b');
        report(&conn, "b", &id('3', 'b'));
        report(&conn, "b", &other);
        for name in [&new, "22222222", "33333333", "44444444", &other] {
            write(dir.path(), name, "text");
        }
        let note = delete(&conn, dir.path(), "a").unwrap();
        assert_eq!(names(dir.path()), ["report_33333333.txt".to_string(), format!("report_{other}.txt"), "report_44444444.txt".into()]);
        assert!(note.contains("another document") && note.ends_with("report_33333333.txt"), "{note}");
        // The last document with that name takes the file along.
        assert_eq!(delete(&conn, dir.path(), "b"), None);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn a_report_file_that_a_person_has_changed_stays_and_is_named() {
        let [longer, same_size, unchanged] = ['1', '2', '3'].map(|start| id(start, 'a'));
        let (db, dir) = with_reports(&[&longer, &same_size, &unchanged]);
        let changed = [write(dir.path(), &longer, "text and a note"), write(dir.path(), &same_size, "mine")];
        write(dir.path(), &unchanged, "text");
        let note = delete(&db.conn.lock().unwrap(), dir.path(), "a").unwrap();
        assert_eq!(names(dir.path()).len(), 2);
        for file in changed {
            let name = file.file_name().unwrap().to_str().unwrap();
            assert!(note.split(". ").any(|said| said.contains("was changed") && said.ends_with(name)), "{note}");
        }
    }

    #[test]
    fn what_is_no_plain_file_or_cannot_be_opened_or_removed_is_named() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let [link, a_folder, unreadable, locked] = [id('1', 'a'), id('2', 'a'), id('3', 'a'), id('4', 'b')];
        let (db, dir) = with_reports(&[&link, &a_folder, &unreadable]);
        let conn = db.conn.lock().unwrap();
        let reports = dir.path().join(REPORTS);
        let own = dir.path().join("somebody.txt");
        fs::write(&own, "text").unwrap();
        symlink(&own, reports.join(format!("report_{link}.txt"))).unwrap();
        fs::create_dir(reports.join(format!("report_{a_folder}.txt"))).unwrap();
        // Two files that may not be read, one of them with a name that another document shares.
        report(&conn, "b", &id('3', 'b'));
        for name in [&unreadable, "33333333"] {
            fs::set_permissions(write(dir.path(), name, "text"), fs::Permissions::from_mode(0o000)).unwrap();
        }
        let note = delete(&conn, dir.path(), "a").unwrap();
        assert_eq!((note.matches("could not be removed").count(), note.matches("was kept").count()), (3, 1), "{note}");
        assert!(own.exists() && names(dir.path()).len() == 4);

        report(&conn, "b", &locked);
        write(dir.path(), &locked, "text");
        fs::set_permissions(&reports, fs::Permissions::from_mode(0o555)).unwrap();
        let note = delete(&conn, dir.path(), "b").unwrap();
        fs::set_permissions(&reports, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(note.contains("could not be removed") && note.contains(&format!("report_{locked}.txt")), "{note}");
    }

    #[test]
    fn an_id_that_the_app_has_not_given_names_no_file() {
        let (db, dir) = with_reports(&["x/../../somebody"]);
        fs::create_dir(dir.path().join(REPORTS).join("report_x")).unwrap();
        let own = dir.path().join("somebody.txt");
        fs::write(&own, "text").unwrap();
        assert_eq!(delete(&db.conn.lock().unwrap(), dir.path(), "a"), None);
        assert!(own.exists());
    }

    /// It can lead to the reports of another installation.
    #[test]
    fn a_link_in_place_of_the_folder_is_not_followed() {
        let new = id('1', 'a');
        let (db, dir) = with_reports(&[&new]);
        let file = write(dir.path(), &new, "text");
        let away = dir.path().join("away");
        fs::rename(dir.path().join(REPORTS), &away).unwrap();
        std::os::unix::fs::symlink(&away, dir.path().join(REPORTS)).unwrap();
        let note = delete(&db.conn.lock().unwrap(), dir.path(), "a").unwrap();
        assert!(note.contains("reports is a link"), "{note}");
        assert!(file.exists());
    }
}
