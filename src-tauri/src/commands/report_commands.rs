use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Manager, State};

use crate::ai::{AiProvider, ExtractionResponse, RiskAssessmentResponse, OllamaProvider, ClaudeProvider, OpenAiProvider};
use crate::db::Database;
use crate::db::{extractions, reports, risk_assessments, settings};
use crate::error::{AppError, AppResult};

fn create_provider(db: &Database) -> AppResult<Arc<dyn AiProvider>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let provider_name = settings::get(&conn, "ai_provider")?
        .unwrap_or_else(|| "ollama".to_string());

    match provider_name.as_str() {
        "ollama" => {
            let url = settings::get(&conn, "ollama_url")?
                .unwrap_or_else(|| "http://localhost:11434".to_string());
            let model = settings::get(&conn, "ollama_model")?
                .unwrap_or_else(|| "llama3".to_string());
            Ok(Arc::new(OllamaProvider::new(url, model)))
        }
        "claude" => {
            let api_key = settings::get(&conn, "claude_api_key")?
                .ok_or_else(|| AppError::Validation("Claude API key not configured".to_string()))?;
            let model = settings::get(&conn, "claude_model")?;
            Ok(Arc::new(ClaudeProvider::new(api_key, model)))
        }
        "openai" => {
            let api_key = settings::get(&conn, "openai_api_key")?
                .ok_or_else(|| AppError::Validation("OpenAI API key not configured".to_string()))?;
            let model = settings::get(&conn, "openai_model")?;
            Ok(Arc::new(OpenAiProvider::new(api_key, model)))
        }
        other => Err(AppError::Validation(format!("Unknown AI provider: {other}"))),
    }
}

pub(super) fn reports_dir(app_handle: &tauri::AppHandle) -> PathBuf {
    app_handle.path().app_data_dir().expect("failed to get app data dir").join("reports")
}

/// The text file that goes with a saved report.
pub(super) fn export_path(reports_dir: &Path, report_id: &str) -> PathBuf {
    reports_dir.join(format!("report_{}.txt", &report_id[..8]))
}

#[tauri::command]
pub async fn generate_report(
    db: State<'_, Database>,
    document_id: String,
    app_handle: tauri::AppHandle,
) -> AppResult<reports::Report> {
    // Get latest extraction and risk assessment
    let (extraction_data, risk_data) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        load_reading(&conn, &document_id)?
    };

    let extraction: ExtractionResponse = serde_json::from_str(&extraction_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse extraction: {e}")))?;

    let risk_flags_parsed: Vec<crate::ai::RiskFlag> = serde_json::from_str(&risk_data.flags)
        .unwrap_or_default();
    let risk_response = RiskAssessmentResponse {
        overall_score: risk_data.overall_score,
        risk_level: risk_data.risk_level.clone(),
        flags: risk_flags_parsed,
        summary: risk_data.summary.clone().unwrap_or_default(),
    };

    let left_out: Vec<crate::ai::RiskFlag> = risk_data
        .left_out_flags
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();

    // Generate AI summary
    let provider = create_provider(&db)?;
    let summary = provider.generate_summary(&extraction, &risk_response).await?;

    // Build report content
    let report_content = build_report_content(&extraction, &risk_response, &left_out, &summary);

    // Save report
    let conn = db.conn.lock().expect("db lock poisoned");
    let report = reports::insert(&conn, &document_id, "full_analysis", &report_content, "text")?;

    // Also export as text file
    let reports_dir = reports_dir(&app_handle);
    std::fs::create_dir_all(&reports_dir)?;
    std::fs::write(export_path(&reports_dir, &report.id), &report_content)?;

    Ok(report)
}

/// The newest risk result and the extraction it was made from, so a report always describes one
/// reading. (The newest extraction may belong to a later reading whose risk step failed.)
fn load_reading(
    conn: &rusqlite::Connection,
    document_id: &str,
) -> AppResult<(String, risk_assessments::RiskAssessment)> {
    let risks = risk_assessments::get_by_document(conn, document_id)?;
    let risk = risks.first().ok_or_else(|| {
        AppError::NotFound("No risk assessment found. Run analysis first.".to_string())
    })?;
    let ext = extractions::get_by_id(conn, &risk.extraction_id).map_err(|e| match e {
        AppError::NotFound(_) => AppError::NotFound(
            "The reading this risk result was made from is no longer stored, so no report can be made from it. Run the analysis again.".to_string(),
        ),
        other => other,
    })?;
    Ok((ext.extracted_data, risk.clone()))
}

fn build_report_content(
    extraction: &ExtractionResponse,
    risk: &RiskAssessmentResponse,
    left_out: &[crate::ai::RiskFlag],
    summary: &str,
) -> String {
    let mut content = String::new();

    content.push_str("═══════════════════════════════════════════════════\n");
    content.push_str("        LEGAL DOCUMENT REVIEW REPORT\n");
    content.push_str("═══════════════════════════════════════════════════\n\n");

    let coverage = match &extraction.coverage {
        Some(c) => c.line(),
        None => "Coverage unknown".to_string(),
    };
    content.push_str(&format!("{coverage}\n\n"));

    content.push_str("EXECUTIVE SUMMARY\n");
    content.push_str("─────────────────\n");
    content.push_str(summary);
    content.push_str("\n\n");

    content.push_str("KEY PARTIES\n");
    content.push_str("───────────\n");
    for party in &extraction.parties {
        content.push_str(&format!("  • {party}\n"));
    }
    content.push('\n');

    if let Some(date) = &extraction.effective_date {
        content.push_str(&format!("Effective Date: {date}\n"));
    }
    if let Some(date) = &extraction.termination_date {
        content.push_str(&format!("Termination Date: {date}\n"));
    }
    content.push('\n');

    content.push_str("EXTRACTED CLAUSES\n");
    content.push_str("─────────────────\n");
    for clause in &extraction.clauses {
        let ref_str = clause.section_reference.as_deref().unwrap_or("N/A");
        content.push_str(&format!(
            "\n[{}] {} (Ref: {})\n  Importance: {}\n  Text: {}\n",
            clause.clause_type.to_uppercase(),
            clause.title,
            ref_str,
            clause.importance,
            clause.text
        ));
    }
    content.push('\n');

    content.push_str("RISK ASSESSMENT\n");
    content.push_str("───────────────\n");
    content.push_str(&format!(
        "Overall Score: {}/100 ({})\n\n",
        risk.overall_score,
        risk.risk_level.to_uppercase()
    ));

    if !risk.flags.is_empty() {
        content.push_str("Risk Flags:\n");
        for flag in &risk.flags {
            let ref_str = flag.clause_reference.as_deref().unwrap_or("General");
            content.push_str(&format!(
                "\n  [{} - {}] {}\n    Ref: {}\n",
                flag.severity.to_uppercase(),
                flag.category.to_uppercase(),
                flag.description,
                ref_str,
            ));
            if let Some(suggestion) = &flag.suggestion {
                content.push_str(&format!("    Suggestion: {suggestion}\n"));
            }
        }
    }

    if !left_out.is_empty() {
        content.push_str(&format!(
            "\nNot counted, because some of the contract could not be read ({}):\n",
            left_out.len()
        ));
        for flag in left_out.iter() {
            content.push_str(&format!("\n  [{}] {}\n", flag.category.to_uppercase(), flag.description));
        }
    }

    content.push_str("\n═══════════════════════════════════════════════════\n");
    content.push_str("Generated by Legal Document Review Assistant\n");

    content
}

#[tauri::command]
pub async fn get_reports(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Vec<reports::Report>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    reports::list_by_document(&conn, &document_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Coverage;

    fn extraction(coverage: Option<Coverage>) -> ExtractionResponse {
        ExtractionResponse {
            parties: vec!["A".into()],
            effective_date: None,
            termination_date: None,
            clauses: vec![],
            contract_type: "lease".into(),
            raw_json: String::new(),
            coverage,
            unconfirmed_types: vec![],
        }
    }

    fn risk() -> RiskAssessmentResponse {
        RiskAssessmentResponse { overall_score: 10, risk_level: "low".into(), flags: vec![], summary: String::new() }
    }

    #[test]
    fn the_report_opens_with_the_coverage_line() {
        let full = Coverage { page_count: 40, read_pages: vec![], windows_total: 2, windows_ok: 2, paged: true, complete: true, empty_pages: vec![], thin_pages: vec![], split_edges: vec![], notes: vec![] };
        let part = Coverage { read_pages: vec![1, 2, 3], complete: false, ..full.clone() };
        let a = build_report_content(&extraction(Some(full)), &risk(), &[], "s");
        let b = build_report_content(&extraction(Some(part)), &risk(), &[], "s");
        let c = build_report_content(&extraction(None), &risk(), &[], "s");
        assert!(a.contains("\nRead all 40 pages\n"));
        assert!(b.contains("\nRead pages 1-3 of 40\n"));
        assert!(c.contains("\nCoverage unknown\n"));
        // The line comes before the summary.
        assert!(a.find("Read all 40 pages").unwrap() < a.find("EXECUTIVE SUMMARY").unwrap());
    }

    #[test]
    fn flags_left_out_of_a_part_reading_are_listed_under_their_own_heading() {
        let flag = crate::ai::RiskFlag {
            about_absence: Some(true),
            category: "indemnification".into(),
            severity: "high".into(),
            description: "There is no indemnification clause.".into(),
            clause_reference: None,
            suggestion: None,
        };
        let with = build_report_content(&extraction(None), &risk(), &[flag], "s");
        assert!(with.contains("Not counted, because some of the contract could not be read (1):"));
        assert!(with.contains("There is no indemnification clause."));
        let without = build_report_content(&extraction(None), &risk(), &[], "s");
        assert!(!without.contains("Not counted"));
    }

    fn two_readings() -> (crate::db::Database, String) {
        use crate::db::{documents, Database};
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = documents::insert(
            &conn,
            &documents::CreateDocument {
                filename: "l.pdf".into(),
                original_path: "l.pdf".into(),
                stored_path: "l.pdf".into(),
                file_hash: "h".into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap();
        let add_ext = |line: &str, complete: bool| {
            let cov = Coverage { page_count: 40, read_pages: if complete { (1..=40).collect() } else { vec![1, 2] }, windows_total: 1, windows_ok: 1, paged: true, complete, empty_pages: vec![], thin_pages: vec![], split_edges: vec![], notes: vec![] };
            let mut e = extraction(Some(cov));
            e.parties = vec![line.into()];
            extractions::insert(&conn, &extractions::CreateExtraction {
                document_id: doc.id.clone(),
                ai_provider: "fake".into(),
                ai_model: None,
                contract_type: "lease".into(),
                extracted_data: serde_json::to_string(&e).unwrap(),
                confidence_score: None,
                processing_time_ms: None,
            }).unwrap()
        };
        let part = add_ext("part reading", false);
        risk_assessments::insert(&conn, &risk_assessments::CreateRiskAssessment {
            document_id: doc.id.clone(),
            extraction_id: part.id.clone(),
            overall_score: 33,
            risk_level: "low".into(),
            flags: "[]".into(),
            left_out_flags: None,
            summary: None,
            ai_provider: "fake".into(),
        }).unwrap();
        // A later full reading whose risk step failed: it has no risk result.
        add_ext("full reading", true);
        drop(conn);
        (db, doc.id)
    }

    #[test]
    fn a_report_describes_the_reading_its_risk_result_belongs_to() {
        let (db, doc) = two_readings();
        let conn = db.conn.lock().unwrap();
        let (data, ra) = load_reading(&conn, &doc).unwrap();
        let ext: ExtractionResponse = serde_json::from_str(&data).unwrap();
        assert_eq!(ext.parties, vec!["part reading".to_string()], "not the newer full reading");
        assert_eq!(ra.overall_score, 33);
        let report = build_report_content(&ext, &risk(), &[], "s");
        assert!(report.contains("Read pages 1-2 of 40"), "{report}");
        assert!(!report.contains("Read all 40 pages"));
    }

    #[test]
    fn a_missing_extraction_is_said_not_guessed() {
        let (db, doc) = two_readings();
        let conn = db.conn.lock().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF; DELETE FROM extractions WHERE extracted_data LIKE '%part reading%';").unwrap();
        let err = load_reading(&conn, &doc).unwrap_err();
        assert!(err.to_string().contains("no longer stored"), "{err}");
    }
}
