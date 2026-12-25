use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::ai::{level_of, ExtractionResponse, RiskFlag};
use crate::analysis::risk_rules::UNCHECKED_NOTE;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskAssessment {
    pub id: String,
    pub document_id: String,
    pub extraction_id: String,
    pub overall_score: i32,
    /// The worse of the score's level and the stored word. An older app stored the model's own word.
    pub risk_level: String,
    pub flags: String,
    /// Flags about something missing that a part reading left out of the count (JSON), if any.
    pub left_out_flags: Option<String>,
    /// Clauses left out of the score because their quote is not in the contract. `None`: the score
    /// was made before quotes were checked.
    pub unconfirmed_clauses: Option<i32>,
    pub summary: Option<String>,
    pub ai_provider: String,
    pub created_at: String,
}

pub struct CreateRiskAssessment {
    pub document_id: String,
    pub extraction_id: String,
    pub overall_score: i32,
    pub risk_level: String,
    pub flags: String,
    pub left_out_flags: Option<String>,
    pub unconfirmed_clauses: i32,
    pub summary: Option<String>,
    pub ai_provider: String,
}

pub fn insert(conn: &Connection, ra: &CreateRiskAssessment) -> AppResult<RiskAssessment> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, left_out_flags, unconfirmed_clauses)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![id, ra.document_id, ra.extraction_id, ra.overall_score, ra.risk_level, ra.flags, ra.summary, ra.ai_provider, ra.left_out_flags, ra.unconfirmed_clauses],
    )?;
    get_by_id(conn, &id)
}

pub fn get_by_id(conn: &Connection, id: &str) -> AppResult<RiskAssessment> {
    conn.query_row(
        "SELECT id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, created_at, left_out_flags, unconfirmed_clauses
         FROM risk_assessments WHERE id = ?1",
        params![id],
        |row| {
            Ok(RiskAssessment {
                id: row.get(0)?,
                document_id: row.get(1)?,
                extraction_id: row.get(2)?,
                overall_score: row.get(3)?,
                risk_level: level_of(row.get(3)?, &row.get::<_, String>(4)?).to_string(),
                flags: row.get(5)?,
                summary: row.get(6)?,
                ai_provider: row.get(7)?,
                created_at: row.get(8)?,
                left_out_flags: row.get(9)?,
                unconfirmed_clauses: row.get(10)?,
            })
        },
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => AppError::NotFound(format!("RiskAssessment {id} not found")),
        other => AppError::Database(other),
    })
}

pub fn get_by_document(conn: &Connection, document_id: &str) -> AppResult<Vec<RiskAssessment>> {
    let mut stmt = conn.prepare(
        "SELECT id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, created_at, left_out_flags, unconfirmed_clauses
         FROM risk_assessments WHERE document_id = ?1 ORDER BY created_at DESC",
    )?;
    let mut results = stmt
        .query_map(params![document_id], |row| {
            Ok(RiskAssessment {
                id: row.get(0)?,
                document_id: row.get(1)?,
                extraction_id: row.get(2)?,
                overall_score: row.get(3)?,
                risk_level: level_of(row.get(3)?, &row.get::<_, String>(4)?).to_string(),
                flags: row.get(5)?,
                summary: row.get(6)?,
                ai_provider: row.get(7)?,
                created_at: row.get(8)?,
                left_out_flags: row.get(9)?,
                unconfirmed_clauses: row.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for result in &mut results {
        label_what_a_failed_part_may_hold(conn, result)?;
    }
    Ok(results)
}

/// An older app called a reading whole although a part of it had failed. Its score counted flags
/// about something missing, so they stay, but they say what they are worth.
fn label_what_a_failed_part_may_hold(conn: &Connection, result: &mut RiskAssessment) -> AppResult<()> {
    let reading: Option<String> = conn
        .query_row("SELECT extracted_data FROM extractions WHERE id = ?1", params![result.extraction_id], |row| row.get(0))
        .optional()?;
    let coverage = reading.and_then(|data| serde_json::from_str::<ExtractionResponse>(&data).ok()?.coverage);
    if coverage.is_none_or(|c| !c.complete || c.every_part_answered()) {
        return Ok(());
    }
    let Ok(mut flags) = serde_json::from_str::<Vec<RiskFlag>>(&result.flags) else { return Ok(()) };
    for flag in flags.iter_mut().filter(|f| f.about_absence != Some(false) && !f.description.ends_with(UNCHECKED_NOTE)) {
        flag.description.push_str(UNCHECKED_NOTE);
    }
    result.flags = serde_json::to_string(&flags)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_stored_by_an_older_app_does_not_contradict_its_score() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE extractions (id, extracted_data);
             CREATE TABLE risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, created_at, left_out_flags, unconfirmed_clauses);
             INSERT INTO risk_assessments VALUES ('r', 'd', 'e', 85, 'low', '[]', NULL, 'ollama', 'now', NULL, NULL);
             INSERT INTO risk_assessments VALUES ('t', 'g', 'e', 8, 'Very low risk', '[]', NULL, 'ollama', 'now', NULL, NULL);
             INSERT INTO risk_assessments VALUES ('s', 'f', 'e', 8, 'high', '[]', NULL, 'ollama', 'now', NULL, NULL);",
        )
        .unwrap();
        for (id, document, level) in [("r", "d", "high"), ("s", "f", "high"), ("t", "g", "low")] {
            assert_eq!(get_by_id(&conn, id).unwrap().risk_level, level);
            assert_eq!(get_by_document(&conn, document).unwrap()[0].risk_level, level);
        }
    }

    #[test]
    fn what_an_older_app_called_missing_is_labelled_when_a_part_had_failed() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE extractions (id, extracted_data);
             CREATE TABLE risk_assessments (id, document_id, extraction_id, overall_score, risk_level, flags, summary, ai_provider, created_at, left_out_flags, unconfirmed_clauses);",
        )
        .unwrap();
        let flag = |text: &str, about_absence: Option<bool>| {
            serde_json::json!({"category": "other", "severity": "high", "description": text, "clause_reference": null, "suggestion": null, "about_absence": about_absence})
        };
        let flags = serde_json::json!([flag("No repairs clause found.", Some(true)), flag("The late fee is high.", Some(false)), flag("Unclear.", None)]).to_string();
        for (id, parts_read) in [("whole", 3), ("part", 2)] {
            let reading = serde_json::json!({
                "parties": [], "effective_date": null, "termination_date": null, "clauses": [], "contract_type": "lease", "raw_json": "",
                "coverage": {"page_count": 6, "read_pages": [1, 2, 3, 4, 5, 6], "windows_total": 3, "windows_ok": parts_read, "paged": true, "complete": true},
            });
            conn.execute("INSERT INTO extractions VALUES (?1, ?2)", params![id, reading.to_string()]).unwrap();
            conn.execute("INSERT INTO risk_assessments VALUES (?1, ?1, ?1, 70, 'high', ?2, NULL, 'ollama', 'now', NULL, NULL)", params![id, flags]).unwrap();
        }
        let whole = &get_by_document(&conn, "whole").unwrap()[0];
        assert_eq!((&whole.flags, &whole.left_out_flags), (&flags, &None));
        let part = &get_by_document(&conn, "part").unwrap()[0];
        let said: Vec<RiskFlag> = serde_json::from_str(&part.flags).unwrap();
        let labelled = said.iter().map(|f| f.description.ends_with(UNCHECKED_NOTE)).collect::<Vec<_>>();
        assert_eq!((labelled, &part.left_out_flags), (vec![true, false, true], &None));
    }
}
