//! The text files of reports, in the folder `reports`. They quote the contract, so they go with it.

use std::io::ErrorKind;

use rusqlite::Connection;

use crate::data_folder::DataFolder;
use crate::error::AppResult;

pub const REPORTS: &str = "reports";

/// The names of the report files of one document.
pub struct ReportFiles {
    own: Vec<String>,
    /// Files with the short name of earlier versions that a report of another document has as well.
    shared: Vec<String>,
}

/// Which files belong to the reports of a document. To be asked before its rows are deleted, in the same
/// transaction.
pub fn of_document(conn: &Connection, document_id: &str) -> AppResult<ReportFiles> {
    let mut found = conn.prepare(
        "SELECT id, EXISTS (SELECT 1 FROM reports other
             WHERE other.document_id <> mine.document_id AND substr(other.id, 1, 8) = substr(mine.id, 1, 8))
         FROM reports mine WHERE document_id = ?1",
    )?;
    let rows = found.query_map([document_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)))?;
    let mut files = ReportFiles { own: Vec::new(), shared: Vec::new() };
    for row in rows {
        let (id, shares_its_beginning) = row?;
        // Earlier versions named the file after the first eight characters of the id.
        let short = format!("report_{}.txt", id.chars().take(8).collect::<String>());
        files.own.push(format!("report_{id}.txt"));
        let list = if shares_its_beginning { &mut files.shared } else { &mut files.own };
        list.push(short);
    }
    Ok(files)
}

impl ReportFiles {
    /// Removes the files from the open data folder. Returns a sentence about each one that is still
    /// there. One that is not there is not said, because a person may have moved it.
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
        let kept = self.shared.iter().filter(|name| folder.open(name).is_ok()).map(|name| {
            format!("A report file was kept, because a report of another document has the same name: {}", path.join(name).display())
        });
        let failed = self.own.iter().filter_map(|name| match folder.remove(name) {
            Err(e) if e.kind() != ErrorKind::NotFound => Some(format!("A report file could not be removed ({e}). It was stored as {}", path.join(name).display())),
            _ => None,
        });
        failed.chain(kept).collect()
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
        let db = Database::in_memory().unwrap();
        {
            let conn = db.conn.lock().unwrap();
            for id in ["a", "b"] {
                document(&conn, id);
            }
            for id in ids {
                report(&conn, "a", id);
            }
        }
        let dir = tempfile::tempdir().unwrap();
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

    #[test]
    fn the_report_files_of_a_document_go_with_it_and_no_others() {
        let (db, dir) = with_reports(&["11111111-new", "22222222-old", "33333333-one", "55555555-gone"]);
        let conn = db.conn.lock().unwrap();
        report(&conn, "b", "33333333-two");
        report(&conn, "b", "44444444-other");
        for name in ["11111111-new", "22222222", "33333333", "44444444", "44444444-other"] {
            fs::write(dir.path().join(REPORTS).join(format!("report_{name}.txt")), "text").unwrap();
        }
        let note = delete(&conn, dir.path(), "a").unwrap();
        assert_eq!(names(dir.path()), ["report_33333333.txt", "report_44444444-other.txt", "report_44444444.txt"]);
        assert!(note.contains("was kept") && note.ends_with("report_33333333.txt"), "{note}");
        // The last document with that name takes the file along.
        assert_eq!(delete(&conn, dir.path(), "b"), None);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn what_is_no_plain_file_or_cannot_be_removed_is_named() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (db, dir) = with_reports(&["11111111-link", "22222222-folder"]);
        let conn = db.conn.lock().unwrap();
        let reports = dir.path().join(REPORTS);
        let own = dir.path().join("somebody.txt");
        fs::write(&own, "text").unwrap();
        symlink(&own, reports.join("report_11111111-link.txt")).unwrap();
        fs::create_dir(reports.join("report_22222222-folder.txt")).unwrap();
        let note = delete(&conn, dir.path(), "a").unwrap();
        assert_eq!(note.matches("in its place").count(), 2, "{note}");
        assert!(own.exists() && names(dir.path()).len() == 2);

        report(&conn, "b", "33333333-locked");
        fs::write(reports.join("report_33333333-locked.txt"), "text").unwrap();
        fs::set_permissions(&reports, fs::Permissions::from_mode(0o555)).unwrap();
        let note = delete(&conn, dir.path(), "b").unwrap();
        fs::set_permissions(&reports, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(note.contains("could not be removed") && note.ends_with("report_33333333-locked.txt"), "{note}");
    }

    /// It can lead to the reports of another installation.
    #[test]
    fn a_link_in_place_of_the_folder_is_not_followed() {
        let (db, dir) = with_reports(&["11111111-new"]);
        let away = dir.path().join("away");
        fs::rename(dir.path().join(REPORTS), &away).unwrap();
        fs::write(away.join("report_11111111-new.txt"), "text").unwrap();
        std::os::unix::fs::symlink(&away, dir.path().join(REPORTS)).unwrap();
        let note = delete(&db.conn.lock().unwrap(), dir.path(), "a").unwrap();
        assert!(note.contains("reports is a link"), "{note}");
        assert!(away.join("report_11111111-new.txt").exists());
    }
}
