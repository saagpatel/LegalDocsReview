use rusqlite::Connection;
use crate::error::AppResult;

pub fn run(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS documents (
            id TEXT PRIMARY KEY,
            filename TEXT NOT NULL,
            original_path TEXT NOT NULL,
            stored_path TEXT NOT NULL,
            file_hash TEXT NOT NULL,
            file_size INTEGER NOT NULL,
            contract_type TEXT NOT NULL,
            raw_text TEXT,
            page_count INTEGER,
            processing_status TEXT NOT NULL DEFAULT 'pending',
            error_message TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE TABLE IF NOT EXISTS extractions (
            id TEXT PRIMARY KEY,
            document_id TEXT NOT NULL,
            ai_provider TEXT NOT NULL,
            ai_model TEXT,
            contract_type TEXT NOT NULL,
            extracted_data TEXT NOT NULL,
            confidence_score REAL,
            processing_time_ms INTEGER,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS risk_assessments (
            id TEXT PRIMARY KEY,
            document_id TEXT NOT NULL,
            extraction_id TEXT NOT NULL,
            overall_score INTEGER NOT NULL,
            risk_level TEXT NOT NULL,
            flags TEXT NOT NULL,
            summary TEXT,
            ai_provider TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE,
            FOREIGN KEY (extraction_id) REFERENCES extractions(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS templates (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            contract_type TEXT NOT NULL,
            description TEXT,
            raw_text TEXT NOT NULL,
            extracted_data TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE TABLE IF NOT EXISTS comparisons (
            id TEXT PRIMARY KEY,
            document_a_id TEXT NOT NULL,
            document_b_id TEXT,
            template_id TEXT,
            comparison_type TEXT NOT NULL,
            differences TEXT NOT NULL,
            summary TEXT,
            ai_provider TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (document_a_id) REFERENCES documents(id) ON DELETE CASCADE,
            FOREIGN KEY (document_b_id) REFERENCES documents(id) ON DELETE SET NULL,
            FOREIGN KEY (template_id) REFERENCES templates(id) ON DELETE SET NULL
        );

        CREATE TABLE IF NOT EXISTS reports (
            id TEXT PRIMARY KEY,
            document_id TEXT NOT NULL,
            report_type TEXT NOT NULL,
            content TEXT NOT NULL,
            export_path TEXT,
            format TEXT NOT NULL DEFAULT 'pdf',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        -- Added after the first release. A new table, so old tables stay as they were.
        CREATE TABLE IF NOT EXISTS document_pages (
            document_id TEXT NOT NULL,
            page_number INTEGER NOT NULL,
            text TEXT NOT NULL,
            PRIMARY KEY (document_id, page_number),
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
        );

        -- Documents whose stored PDF the PDF library could not read, with the library version that
        -- failed, so the same file is not read again on every open but a newer library tries again.
        CREATE TABLE IF NOT EXISTS page_backfill_failed (
            document_id TEXT PRIMARY KEY,
            reader_version TEXT NOT NULL DEFAULT '',
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
        );

        -- Contracts marked as the standard that others are compared with.
        CREATE TABLE IF NOT EXISTS document_baselines (
            document_id TEXT PRIMARY KEY,
            FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_extractions_document ON extractions(document_id);
        CREATE INDEX IF NOT EXISTS idx_risk_document ON risk_assessments(document_id);
        CREATE INDEX IF NOT EXISTS idx_comparisons_doc_a ON comparisons(document_a_id);
        CREATE INDEX IF NOT EXISTS idx_reports_document ON reports(document_id);
        "
    )?;
    // Added after the first release, so an older app still finds every column it knows.
    // left_out_flags: flags about something missing that are not counted.
    // unconfirmed_clauses: how many clauses the score left out; empty on scores made before that.
    for (column, kind) in [("left_out_flags", "TEXT"), ("unconfirmed_clauses", "INTEGER")] {
        let present: bool = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('risk_assessments') WHERE name = ?1",
            [column],
            |r| r.get::<_, i64>(0),
        )? > 0;
        if !present {
            conn.execute(&format!("ALTER TABLE risk_assessments ADD COLUMN {column} {kind}"), [])?;
        }
    }
    // Earlier versions kept the comparison with a deleted document, and its quotes, without a name.
    conn.execute(
        "DELETE FROM comparisons WHERE document_b_id IS NULL AND comparison_type IN ('exact_words', 'document_vs_document')",
        [],
    )?;
    Ok(())
}
