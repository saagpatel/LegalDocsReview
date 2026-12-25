//! Old-version database fixture.
//!
//! `tests/fixtures/old-v0-1-0.sqlite` was written by the build that locked
//! rusqlite 0.31 (SQLite 3.45.0), with synthetic rows only. The manifest next
//! to it lists, for each table, the row count and a SHA-256 over every cell.
//! Later builds must open a copy of the fixture and reproduce those numbers.
//! Later migrations may add tables and columns; what is listed must not change.
//!
//! There is no code here to write the fixture again. A later build would write
//! it with a later library, and the test would then prove nothing.

use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::db::Database;

#[derive(Deserialize, Debug, PartialEq)]
struct TableFingerprint {
    columns: Vec<String>,
    rows: i64,
    sha256: String,
}

type Manifest = BTreeMap<String, TableFingerprint>;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture_path() -> PathBuf {
    fixtures_dir().join("old-v0-1-0.sqlite")
}

fn manifest_path() -> PathBuf {
    fixtures_dir().join("old-v0-1-0.manifest.json")
}

fn user_tables(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut info = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"))
        .unwrap();
    info.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// Reads only the given columns, so a column added later changes nothing here.
fn fingerprint(conn: &Connection, table: &str, columns: &[String]) -> TableFingerprint {
    let list = columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let mut stmt = conn
        .prepare(&format!("SELECT {list} FROM \"{table}\" ORDER BY rowid"))
        .unwrap();
    let mut rows = stmt.query([]).unwrap();
    let mut hasher = Sha256::new();
    let mut count = 0i64;
    while let Some(row) = rows.next().unwrap() {
        count += 1;
        for i in 0..columns.len() {
            match row.get_ref(i).unwrap() {
                ValueRef::Null => hasher.update(b"N;"),
                ValueRef::Integer(v) => hasher.update(format!("I{v};").as_bytes()),
                ValueRef::Real(v) => hasher.update(format!("R{:016x};", v.to_bits()).as_bytes()),
                ValueRef::Text(t) => {
                    hasher.update(format!("T{}:", t.len()).as_bytes());
                    hasher.update(t);
                    hasher.update(b";");
                }
                ValueRef::Blob(b) => {
                    hasher.update(format!("B{}:", b.len()).as_bytes());
                    hasher.update(b);
                    hasher.update(b";");
                }
            }
        }
        hasher.update(b"\n");
    }
    let sha256 = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    TableFingerprint { columns: columns.to_vec(), rows: count, sha256 }
}

#[test]
fn old_fixture_opens_with_same_tables_counts_and_contents() {
    let expected: Manifest =
        serde_json::from_str(&std::fs::read_to_string(manifest_path()).unwrap()).unwrap();

    // Work on a copy so the committed file is never touched.
    let dir = std::env::temp_dir().join(format!("ldr-old-fixture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("legal_docs_review.sqlite");
    std::fs::copy(fixture_path(), &copy).unwrap();

    let db = Database::new(&copy).expect("old database must open and migrate");
    let conn = db.conn.lock().unwrap();

    let tables = user_tables(&conn);
    for (table, want) in &expected {
        assert!(tables.contains(table), "table {table} is missing after opening the old database");
        let present = columns(&conn, table);
        for column in &want.columns {
            assert!(present.contains(column), "column {column} is missing from {table}");
        }
        assert_eq!(&fingerprint(&conn, table, &want.columns), want, "{table} changed");
    }
    drop(conn);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn moving_old_templates_to_baseline_documents_keeps_every_old_row() {
    let expected: Manifest =
        serde_json::from_str(&std::fs::read_to_string(manifest_path()).unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("ldr-old-fixture-baselines-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("legal_docs_review.sqlite");
    std::fs::copy(fixture_path(), &copy).unwrap();

    let db = Database::new(&copy).unwrap();
    let conn = db.conn.lock().unwrap();
    assert_eq!(crate::db::baselines::migrate_templates(&conn).unwrap(), 2);

    // The four documents that were there are what they were.
    let cols = &expected["documents"].columns;
    let list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE old_docs AS SELECT {list} FROM documents WHERE rowid <= 4 ORDER BY rowid"
    ))
    .unwrap();
    assert_eq!(&fingerprint(&conn, "old_docs", cols), &expected["documents"]);
    // One new baseline document per template, carrying the template's text.
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0)).unwrap();
    assert_eq!(total, 6);
    let text: String = conn
        .query_row(
            "SELECT d.raw_text FROM documents d JOIN document_baselines b ON b.document_id = d.id
             WHERE b.source_template_id = 'tpl-0001'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(text, "Standard mutual NDA text with a two year term.");
    // Every other old table, the templates table included, is untouched.
    for (table, want) in &expected {
        if table != "documents" {
            assert_eq!(&fingerprint(&conn, table, &want.columns), want, "{table} changed");
        }
    }
    drop(conn);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
