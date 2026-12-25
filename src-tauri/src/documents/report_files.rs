//! The text files of reports, in the app's folder `reports`. They quote the contract, so they go with it.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::AppResult;

/// The report files of one document.
pub struct ReportFiles {
    own: Vec<PathBuf>,
    /// Files with the short name of earlier versions that a report of another document has as well.
    shared: Vec<PathBuf>,
}

/// Which files belong to the reports of a document. To be asked before its rows are deleted.
pub fn of_document(conn: &Connection, document_id: &str, folder: &Path) -> AppResult<ReportFiles> {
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
        let short = folder.join(format!("report_{}.txt", id.chars().take(8).collect::<String>()));
        files.own.push(folder.join(format!("report_{id}.txt")));
        let list = if shares_its_beginning { &mut files.shared } else { &mut files.own };
        list.push(short);
    }
    Ok(files)
}

impl ReportFiles {
    /// Removes the files. Returns a sentence about each one that is still there.
    pub fn remove(self) -> Vec<String> {
        let mut notes = Vec::new();
        for path in self.own {
            // A link or a folder is not what the app has put there. `remove_file` never follows a link.
            let removed = match fs::symlink_metadata(&path) {
                Ok(entry) if !entry.is_file() => {
                    notes.push(format!("There is a link or a folder in place of a report file, which was left alone: {}", path.display()));
                    continue;
                }
                Ok(_) => fs::remove_file(&path),
                Err(error) => Err(error),
            };
            match removed {
                Err(e) if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    notes.push(format!("A report file could not be removed ({e}): {}", path.display()));
                }
                _ => {}
            }
        }
        for path in self.shared.iter().filter(|path| fs::symlink_metadata(path).is_ok()) {
            notes.push(format!("A report file was kept, because a report of another document has the same name: {}", path.display()));
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{documents, Database};
    use crate::documents::store;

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

    fn report(conn: &Connection, document: &str, id: &str) {
        conn.execute("INSERT INTO reports (id, document_id, report_type, content) VALUES (?1, ?2, 'full_analysis', 'text')", [id, document]).unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_report_files_of_a_document_go_with_it_and_no_others() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        for id in ["a", "b"] {
            document(&conn, id);
        }
        report(&conn, "a", "11111111-new");
        report(&conn, "a", "22222222-old");
        report(&conn, "a", "33333333-one");
        report(&conn, "b", "33333333-two");
        report(&conn, "b", "44444444-other");
        for name in ["11111111-new", "22222222", "33333333", "44444444", "44444444-other"] {
            fs::write(dir.path().join(format!("report_{name}.txt")), "text").unwrap();
        }
        let files = of_document(&conn, "a", dir.path()).unwrap();
        store::forget(&conn, "a").unwrap();
        let notes = files.remove();
        assert_eq!(names(dir.path()), ["report_33333333.txt", "report_44444444-other.txt", "report_44444444.txt"]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("was kept") && notes[0].contains("report_33333333.txt"), "{notes:?}");
        // The last document with that name takes the file along.
        assert!(of_document(&conn, "b", dir.path()).unwrap().remove().is_empty());
        assert!(names(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_report_file_that_cannot_be_removed_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        document(&conn, "a");
        report(&conn, "a", "11111111-new");
        fs::write(dir.path().join("report_11111111-new.txt"), "text").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let notes = of_document(&conn, "a", dir.path()).unwrap().remove();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(names(dir.path()), ["report_11111111-new.txt"]);
        assert!(notes.len() == 1 && notes[0].contains("could not be removed") && notes[0].contains("report_11111111-new.txt"), "{notes:?}");
    }
    #[cfg(unix)]
    #[test]
    fn a_link_or_a_folder_in_place_of_a_report_file_is_left_alone() {
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        document(&conn, "a");
        report(&conn, "a", "11111111-link");
        report(&conn, "a", "22222222-folder");
        let (own, link) = (dir.path().join("somebody.txt"), dir.path().join("report_11111111-link.txt"));
        fs::write(&own, "text").unwrap();
        std::os::unix::fs::symlink(&own, &link).unwrap();
        fs::create_dir(dir.path().join("report_22222222-folder.txt")).unwrap();
        let notes = of_document(&conn, "a", dir.path()).unwrap().remove();
        assert!(notes.len() == 2 && notes.iter().all(|note| note.contains("left alone")), "{notes:?}");
        assert_eq!(names(dir.path()), ["report_11111111-link.txt", "report_22222222-folder.txt", "somebody.txt"]);
    }
}
