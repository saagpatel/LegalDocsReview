//! The text files of reports, in the folder `reports`. They quote the contract, so they go with it.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read};

use rusqlite::Connection;

use super::store::is_uploaded as is_from_the_app;
use crate::data_folder::{DataFolder, OpenFolder};
use crate::error::AppResult;

pub const REPORTS: &str = "reports";

/// The report files of one document by their names. Earlier versions gave a short name, which several
/// reports can have.
pub struct ReportFiles(BTreeMap<String, Texts>);

/// What the app can have written into a file of this name.
#[derive(Default)]
struct Texts {
    own: Vec<String>,
    /// For another document.
    others: Vec<String>,
}

/// Which files belong to the reports of a document. To be asked before its rows are deleted, in the same
/// transaction.
pub fn of_document(conn: &Connection, document_id: &str) -> AppResult<ReportFiles> {
    let mut own = conn.prepare("SELECT id, content FROM reports WHERE document_id = ?1")?;
    let mut others = conn.prepare("SELECT content FROM reports WHERE document_id <> ?1 AND substr(id, 1, 8) = ?2")?;
    let mut files = BTreeMap::<_, Texts>::new();
    for row in own.query_map([document_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))? {
        let (id, content) = row?;
        // Any other id could lead out of the folder.
        if !is_from_the_app(&id) {
            continue;
        }
        // The short name has the first eight characters of the id.
        let short = files.entry(format!("report_{}.txt", &id[..8])).or_default();
        short.own.push(content.clone());
        short.others = others.query_map([document_id, &id[..8]], |row| row.get(0))?.collect::<Result<_, _>>()?;
        files.entry(format!("report_{id}.txt")).or_default().own.push(content);
    }
    Ok(ReportFiles(files))
}

impl Texts {
    /// The content of a file, but no more than shows that it is none of these texts.
    fn read(&self, folder: &OpenFolder, name: &str) -> io::Result<Vec<u8>> {
        let longest = self.own.iter().chain(&self.others).map(String::len).max().unwrap_or(0);
        let mut found = Vec::new();
        folder.open(name)?.take(longest as u64 + 1).read_to_end(&mut found)?;
        Ok(found)
    }
}

impl ReportFiles {
    /// Removes the files from the open data folder, but only those that are as the app wrote them for
    /// this document. Returns a sentence about each one that is still there. One that is not there is
    /// not said, because a person may have moved it.
    pub fn remove(self, data: &DataFolder) -> Vec<String> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let path = data.path.join(REPORTS);
        let folder = match data.folder(REPORTS) {
            Ok(folder) => folder,
            Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(e) => return vec![format!("The text files of its reports could not be removed ({e}). They were stored in {}", path.display())],
        };
        let stays = |(name, texts): (&String, &Texts)| {
            let file = path.join(name);
            let removed = texts.read(&folder, name).and_then(|found| {
                let is_one_of = |texts: &[String]| texts.iter().any(|text| text.as_bytes() == found);
                if is_one_of(&texts.others) {
                    return Ok(Some(format!("A report file was kept, because it is the one of a report of another document: {}", file.display())));
                }
                if !is_one_of(&texts.own) {
                    return Ok(Some(format!("A report file was kept, because it is not as the app wrote it for this document: {}", file.display())));
                }
                folder.remove(name).map(|()| None)
            });
            match removed {
                Ok(kept) => kept,
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => Some(format!("A report file could not be removed ({e}). It was stored as {}", file.display())),
            }
        };
        self.0.iter().filter_map(stays).collect()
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
        report_with(conn, document, id, "text");
    }

    fn report_with(conn: &Connection, document: &str, id: &str, content: &str) {
        conn.execute("INSERT INTO reports (id, document_id, report_type, content) VALUES (?1, ?2, 'full_analysis', ?3)", [id, document, content]).unwrap();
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

    /// An earlier version wrote only one of the reports with the same short name into the file.
    #[test]
    fn a_file_whose_name_several_reports_share_belongs_to_the_one_it_holds() {
        for (holds, stays) in [("first of a", false), ("second of a", false), ("of b", true), ("of somebody", true)] {
            let (db, dir) = with_reports(&[]);
            let conn = db.conn.lock().unwrap();
            report_with(&conn, "a", &id('1', 'a'), "first of a");
            report_with(&conn, "a", &id('1', 'c'), "second of a");
            report_with(&conn, "b", &id('1', 'b'), "of b");
            let file = write(dir.path(), "11111111", holds);
            let note = delete(&conn, dir.path(), "a");
            assert_eq!((file.exists(), note.is_some()), (stays, stays), "{holds}");
            assert_eq!(note.is_some_and(|note| note.contains("another document")), holds == "of b", "{holds}");
        }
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
            assert!(note.split(". ").any(|said| said.contains("not as the app wrote it") && said.ends_with(name)), "{note}");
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
        assert_eq!(note.matches("could not be removed").count(), 4, "{note}");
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
