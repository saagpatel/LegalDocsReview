use tauri::State;

use crate::ai::create_provider;
use crate::analysis;
use crate::db::Database;
use crate::db::{extractions, risk_assessments};
use crate::error::AppResult;

#[tauri::command]
pub async fn analyze_document(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<AnalysisResult> {
    let provider = create_provider(&db)?;
    let (extraction, risk) = analysis::run_full_analysis(&db, provider, &document_id).await?;

    let extraction_data: serde_json::Value = serde_json::from_str(&extraction.extracted_data)
        .unwrap_or(serde_json::Value::Null);
    let risk_flags: serde_json::Value = serde_json::from_str(&risk.flags)
        .unwrap_or(serde_json::Value::Null);

    Ok(AnalysisResult {
        extraction_id: extraction.id,
        risk_assessment_id: risk.id,
        extraction_data,
        overall_score: risk.overall_score,
        risk_level: risk.risk_level,
        risk_flags,
        summary: risk.summary,
    })
}

#[tauri::command]
pub async fn get_extractions(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Vec<extractions::Extraction>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    extractions::list_by_document(&conn, &document_id)
}

#[tauri::command]
pub async fn get_risk_assessments(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Vec<risk_assessments::RiskAssessment>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    risk_assessments::get_by_document(&conn, &document_id)
}

#[tauri::command]
pub async fn get_clause_review(
    db: State<'_, Database>,
    document_id: String,
    extraction_id: String,
) -> AppResult<analysis::ClauseReview> {
    let conn = db.conn.lock().expect("db lock poisoned");
    analysis::clause_review(&conn, &document_id, &extraction_id)
}

#[derive(serde::Serialize)]
pub struct AnalysisResult {
    pub extraction_id: String,
    pub risk_assessment_id: String,
    pub extraction_data: serde_json::Value,
    pub overall_score: i32,
    pub risk_level: String,
    pub risk_flags: serde_json::Value,
    pub summary: Option<String>,
}
