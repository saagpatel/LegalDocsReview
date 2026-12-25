//! The text files that go with saved reports.

use std::fs;
use std::io::Write;
use std::path::Path;

use rusqlite::Connection;

use crate::db::reports::{self, Report};
use crate::error::{AppError, AppResult};
use crate::private_file;

/// The whole id is in the name. The first eight characters, as earlier versions had it, can be the
/// same for two reports, and then one would replace the other's file.
pub fn file_name(report_id: &str) -> String {
    format!("report_{report_id}.txt")
}

/// Writes the file of a report that was just saved. Only its owner can read it, because it quotes
/// the contract.
pub fn write(conn: &Connection, reports_dir: &Path, report: &Report) -> AppResult<()> {
    fs::create_dir_all(reports_dir)?;
    let path = reports_dir.join(file_name(&report.id));
    let mut file = private_file::create_new(&path)?;
    let written = file.write_all(report.content.as_bytes()).map_err(AppError::from);
    // Another instance of the app may have deleted the document with its reports since.
    let wanted = written.and_then(|()| reports::get_by_id(conn, &report.id));
    if wanted.is_err() {
        let _ = fs::remove_file(&path);
    }
    wanted.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(id: &str, content: &str) -> Report {
        Report {
            id: id.into(),
            document_id: "d".into(),
            report_type: "full_analysis".into(),
            content: content.into(),
            export_path: None,
            format: "text".into(),
            created_at: String::new(),
        }
    }

    fn with_rows(ids: &[&str]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run(&conn).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        for id in ids {
            conn.execute("INSERT INTO reports (id, document_id, report_type, content) VALUES (?1, 'd', 't', 'c')", [id]).unwrap();
        }
        conn
    }

    const ONE: &str = "3f1c9ab0-0f5e-4a39-9d43-0d2c3a6f7b11";
    const TWO: &str = "3f1c9ab0-77aa-4c02-8b1e-5e9d1c2b3a44";

    #[test]
    fn two_reports_whose_ids_begin_alike_have_a_file_each() {
        let dir = tempfile::tempdir().unwrap();
        let reports = dir.path().join("reports");
        let conn = with_rows(&[ONE, TWO]);
        write(&conn, &reports, &report(ONE, "one")).unwrap();
        write(&conn, &reports, &report(TWO, "two")).unwrap();
        let text = |id| fs::read_to_string(reports.join(file_name(id))).unwrap();
        assert_eq!((text(ONE), text(TWO)), ("one".into(), "two".into()));
        // A file that is there already is never replaced.
        assert!(write(&conn, &reports, &report(ONE, "again")).is_err());
        assert_eq!(text(ONE), "one");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_a_report_file() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        write(&with_rows(&[ONE]), dir.path(), &report(ONE, "one")).unwrap();
        assert_eq!(fs::metadata(dir.path().join(file_name(ONE))).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_report_deleted_while_its_file_was_written_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(write(&with_rows(&[]), dir.path(), &report(ONE, "one")).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
