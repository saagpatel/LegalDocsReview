//! Old-version database fixture.
//!
//! `tests/fixtures/old-v0-1-0.sqlite` was written by the build that locked
//! rusqlite 0.31 (SQLite 3.45.0), with synthetic rows only. The manifest next
//! to it lists, for each table, the row count and a SHA-256 over every cell.
//! Later builds must open a copy of the fixture and reproduce those numbers.
//! Tables added by later migrations are allowed; the listed ones must not change.

use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::db::Database;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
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

fn fingerprint(conn: &Connection, table: &str) -> TableFingerprint {
    fingerprint_where(conn, table, "1 = 1")
}

fn fingerprint_where(conn: &Connection, table: &str, filter: &str) -> TableFingerprint {
    let mut info = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"))
        .unwrap();
    let columns: Vec<String> = info
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM \"{table}\" WHERE {filter} ORDER BY rowid"))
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
    TableFingerprint { columns, rows: count, sha256 }
}

fn manifest_of(conn: &Connection) -> Manifest {
    user_tables(conn)
        .into_iter()
        .map(|t| {
            let fp = fingerprint(conn, &t);
            (t, fp)
        })
        .collect()
}

/// Run once, with the old build, to write the fixture. Ignored in normal runs.
#[test]
#[ignore]
fn write_old_fixture() {
    let path = fixture_path();
    let _ = std::fs::remove_file(&path);
    {
        let db = Database::new(&path).unwrap();
        let conn = db.conn.lock().unwrap();
        conn.execute_batch(SAMPLE_ROWS).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
            .unwrap();
    }
    let conn = Connection::open(&path).unwrap();
    let manifest = manifest_of(&conn);
    std::fs::write(
        manifest_path(),
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .unwrap();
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
    let actual = manifest_of(&conn);

    for (table, want) in &expected {
        let got = actual
            .get(table)
            .unwrap_or_else(|| panic!("table {table} is missing after opening the old database"));
        assert_eq!(got.rows, want.rows, "row count changed in {table}");
        assert_eq!(got.columns[..want.columns.len()], want.columns[..], "columns changed in {table}");
        assert_eq!(got.sha256, want.sha256, "contents changed in {table}");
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

    // The four documents that were there are byte for byte what they were.
    let old_docs = fingerprint_where(&conn, "documents", "rowid <= 4");
    assert_eq!(old_docs.rows, 4);
    assert_eq!(old_docs.sha256, expected["documents"].sha256);
    // Two new documents, one per template, both baselines with the template's text.
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0)).unwrap();
    assert_eq!(total, 6);
    let baseline_text: String = conn
        .query_row(
            "SELECT d.raw_text FROM documents d JOIN document_baselines b ON b.document_id = d.id
             WHERE b.source_template_id = 'tpl-0001'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(baseline_text, "Standard mutual NDA text with a two year term.");
    // Every other old table, the templates table included, is untouched.
    let actual = manifest_of(&conn);
    for (table, want) in &expected {
        if table != "documents" {
            assert_eq!(actual[table].sha256, want.sha256, "{table} changed");
            assert_eq!(actual[table].rows, want.rows, "{table} changed");
        }
    }
    // The comparison that pointed at a template still points at it.
    let tpl: String = conn.query_row("SELECT template_id FROM comparisons WHERE id = 'cmp-0001'", [], |r| r.get(0)).unwrap();
    assert_eq!(tpl, "tpl-0001");
    drop(conn);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

const SAMPLE_ROWS: &str = r#"
INSERT INTO documents (id, filename, original_path, stored_path, file_hash, file_size, contract_type, raw_text, page_count, processing_status, error_message, created_at, updated_at) VALUES
 ('doc-0001', 'sample-nda.pdf', '/sample/in/sample-nda.pdf', '/sample/store/doc-0001.pdf', 'hash-0001', 20480, 'nda', 'This Mutual Non-Disclosure Agreement is made between Party A and Party B. Confidential Information means any non-public information. The term is two years.', 3, 'analyzed', NULL, '2026-01-05 09:00:00', '2026-01-05 09:02:00'),
 ('doc-0002', 'sample-lease.pdf', '/sample/in/sample-lease.pdf', '/sample/store/doc-0002.pdf', 'hash-0002', 40960, 'lease', 'This Lease is made between Landlord Example LLC and Tenant Example Inc. Rent is 1,000 per month. Café “quotes” and a snowman ☃ are here.', 12, 'analyzed', NULL, '2026-01-06 10:00:00', '2026-01-06 10:05:00'),
 ('doc-0003', 'sample-broken.pdf', '/sample/in/sample-broken.pdf', '/sample/store/doc-0003.pdf', 'hash-0003', 512, 'other', NULL, NULL, 'failed', 'could not read the file', '2026-01-07 11:00:00', '2026-01-07 11:00:01'),
 ('doc-0004', 'sample-pending.pdf', '/sample/in/sample-pending.pdf', '/sample/store/doc-0004.pdf', 'hash-0004', 1024, 'services', NULL, NULL, 'pending', NULL, '2026-01-08 12:00:00', '2026-01-08 12:00:00');

INSERT INTO extractions (id, document_id, ai_provider, ai_model, contract_type, extracted_data, confidence_score, processing_time_ms, created_at) VALUES
 ('ext-0001', 'doc-0001', 'ollama', 'llama3', 'nda', '{"clauses":[{"type":"confidentiality","text":"Confidential Information means any non-public information.","summary":"Defines confidential information"}]}', 0.82, 4200, '2026-01-05 09:01:00'),
 ('ext-0002', 'doc-0002', 'claude', 'sample-model', 'lease', '{"clauses":[{"type":"rent","text":"Rent is 1,000 per month.","summary":"Monthly rent"}]}', 0.91, 3100, '2026-01-06 10:03:00'),
 ('ext-0003', 'doc-0002', 'openai', NULL, 'lease', '{"clauses":[]}', NULL, NULL, '2026-01-06 10:04:00');

INSERT INTO risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, created_at) VALUES
 ('risk-0001', 'doc-0001', 'ext-0001', 35, 'low', '[{"severity":"low","title":"Term is two years"}]', 'A short, ordinary NDA.', 'ollama', '2026-01-05 09:02:00'),
 ('risk-0002', 'doc-0002', 'ext-0002', 72, 'high', '[{"severity":"high","title":"Missing termination clause"}]', NULL, 'claude', '2026-01-06 10:05:00');

INSERT INTO templates (id, name, contract_type, description, raw_text, extracted_data, created_at, updated_at) VALUES
 ('tpl-0001', 'Standard NDA', 'nda', 'House template', 'Standard mutual NDA text with a two year term.', '{"clauses":[]}', '2026-01-04 08:00:00', '2026-01-04 08:00:00'),
 ('tpl-0002', 'Standard lease', 'lease', NULL, 'Standard lease text.', NULL, '2026-01-04 08:30:00', '2026-01-04 08:30:00');

INSERT INTO comparisons (id, document_a_id, document_b_id, template_id, comparison_type, differences, summary, ai_provider, created_at) VALUES
 ('cmp-0001', 'doc-0001', NULL, 'tpl-0001', 'template', '[{"section":"Term","change":"two years vs one year"}]', 'One difference.', 'ollama', '2026-01-05 09:10:00'),
 ('cmp-0002', 'doc-0001', 'doc-0002', NULL, 'document', '[]', NULL, NULL, '2026-01-06 10:10:00');

INSERT INTO reports (id, document_id, report_type, content, export_path, format, created_at) VALUES
 ('rep-0001', 'doc-0001', 'full', '# Report for sample-nda.pdf

Low risk.', '/sample/out/sample-nda.md', 'markdown', '2026-01-05 09:20:00'),
 ('rep-0002', 'doc-0002', 'summary', 'Summary text.', NULL, 'pdf', '2026-01-06 10:20:00');

INSERT INTO settings (key, value, updated_at) VALUES
 ('ai_provider', 'ollama', '2026-01-01 00:00:00'),
 ('ollama_url', 'http://localhost:11434', '2026-01-01 00:00:00'),
 ('ollama_model', 'llama3', '2026-01-01 00:00:00');
"#;
