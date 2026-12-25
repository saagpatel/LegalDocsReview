pub(crate) mod risk_rules;
pub(crate) mod reading;
pub(crate) mod compare;
#[cfg(test)]
mod compare_tests;
pub(crate) mod verify;
pub(crate) mod report;
#[cfg(test)]
mod verify_tests;
#[cfg(test)]
mod risk_parts_tests;
#[cfg(test)]
mod reading_flow_tests;

use std::sync::Arc;
use std::time::Instant;

use crate::ai::{AiProvider, ContractType, ExtractionResponse};
#[cfg(test)]
use crate::ai::RiskFlag;
use crate::db::{Database, documents, extractions, pages, risk_assessments};
use crate::error::{AppError, AppResult};

/// Pages to read. Documents whose PDF is gone fall back to the whole text without page numbers.
pub(crate) fn pages_to_read(conn: &rusqlite::Connection, document_id: &str) -> AppResult<(Vec<reading::ReadPage>, String)> {
    let doc = documents::get_by_id(conn, document_id)?;
    let stored = pages::ensure(conn, document_id)?;
    let read_pages: Vec<reading::ReadPage> = if stored.is_empty() {
        let text = doc.raw_text.ok_or_else(|| {
            AppError::Validation("Document text not yet extracted".to_string())
        })?;
        vec![reading::ReadPage { number: 0, text }]
    } else {
        stored
            .into_iter()
            .map(|p| reading::ReadPage { number: p.page_number as u32, text: p.text })
            .collect()
    };
    Ok((read_pages, doc.contract_type))
}

pub async fn run_extraction(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
) -> AppResult<extractions::Extraction> {
    run_extraction_with(db, provider, document_id, reading::MAX_WINDOWS).await
}

pub async fn run_extraction_with(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
    max_windows: usize,
) -> AppResult<extractions::Extraction> {
    let (read_pages, contract_type_str) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        pages_to_read(&conn, document_id)?
    };

    let contract_type = contract_type_str
        .parse::<ContractType>()
        .map_err(|_| AppError::Validation(format!("Unknown contract type: {contract_type_str}")))?;

    // Update status to analyzing
    {
        let conn = db.conn.lock().expect("db lock poisoned");
        documents::update_status(&conn, document_id, "analyzing", None)?;
    }

    let start = Instant::now();
    let extraction = reading::read_contract(&provider, &read_pages, &contract_type, max_windows).await;
    let elapsed_ms = start.elapsed().as_millis() as i64;

    match extraction {
        Ok(result) => {
            let conn = db.conn.lock().expect("db lock poisoned");
            let extraction_record = extractions::insert(
                &conn,
                &extractions::CreateExtraction {
                    document_id: document_id.to_string(),
                    ai_provider: provider.name().to_string(),
                    ai_model: None,
                    contract_type: contract_type_str,
                    extracted_data: serde_json::to_string(&result)
                        .map_err(AppError::Json)?,
                    confidence_score: None,
                    processing_time_ms: Some(elapsed_ms),
                },
            )?;
            documents::update_status(&conn, document_id, "extracted", None)?;
            Ok(extraction_record)
        }
        Err(e) => {
            let conn = db.conn.lock().expect("db lock poisoned");
            documents::update_status(&conn, document_id, "error", Some(&e.to_string()))?;
            Err(e)
        }
    }
}

pub async fn run_risk_assessment(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
    extraction_id: &str,
) -> AppResult<risk_assessments::RiskAssessment> {
    let (extraction_data, contract_type_str) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let ext = extractions::get_by_id(&conn, extraction_id)?;
        (ext.extracted_data, ext.contract_type)
    };

    let contract_type = contract_type_str
        .parse::<ContractType>()
        .map_err(|_| AppError::Validation(format!("Unknown contract type: {contract_type_str}")))?;

    let extraction: ExtractionResponse = serde_json::from_str(&extraction_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse stored extraction: {e}")))?;

    // Without a recorded full reading (a part reading, or a result from before coverage was
    // recorded) nothing may be called missing.
    let complete = extraction.coverage.as_ref().is_some_and(|c| c.complete);

    // Check every quote against the contract. A clause whose quote is not in the text stays in
    // the result as "present, unconfirmed": it blocks a missing flag, but it is not shown to the
    // scorer as evidence and does not move the score.
    let (read_pages, _) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        pages_to_read(&conn, document_id)?
    };
    let checks = verify::check_clauses(&read_pages, &extraction.clauses);
    let unconfirmed = verify::unconfirmed_types(&extraction.clauses, &checks);
    let mut for_scoring = extraction.clone();
    for_scoring.clauses = extraction
        .clauses
        .iter()
        .zip(&checks)
        .filter(|(_, k)| k.confirmed)
        .map(|(c, _)| c.clone())
        .collect();
    for_scoring.unconfirmed_types = unconfirmed.clone();
    for_scoring.raw_json = String::new();

    let mut risk_result = score_in_parts(&provider, &for_scoring, &contract_type).await?;

    if !complete {
        risk_result.flags.retain(|f| !risk_rules::claims_missing(&f.description));
    }
    risk_result
        .flags
        .retain(|f| !(risk_rules::claims_missing(&f.description) && risk_rules::mentions_any_type(&f.description, &f.category, &unconfirmed)));

    // Apply rule-based risk checks
    let rule_flags = risk_rules::apply_rules(&extraction, &contract_type, complete);
    risk_result.flags.extend(rule_flags);

    // Recalculate score if rule-based flags bumped severity
    if risk_result.flags.iter().any(|f| f.severity == "high") && risk_result.overall_score < 67 {
        risk_result.overall_score = 67.max(risk_result.overall_score);
        risk_result.risk_level = "high".to_string();
    }

    let conn = db.conn.lock().expect("db lock poisoned");
    let ra = risk_assessments::insert(
        &conn,
        &risk_assessments::CreateRiskAssessment {
            document_id: document_id.to_string(),
            extraction_id: extraction_id.to_string(),
            overall_score: risk_result.overall_score,
            risk_level: risk_result.risk_level.clone(),
            flags: serde_json::to_string(&risk_result.flags)
                .map_err(AppError::Json)?,
            summary: Some(risk_result.summary),
            ai_provider: provider.name().to_string(),
        },
    )?;

    documents::update_status(&conn, document_id, "analyzed", None)?;

    Ok(ra)
}

/// Score the clauses in parts when they do not fit one call, and merge the answers. A part saw
/// only some of the clauses, so it is told not to call anything missing, and any flag that still
/// claims a missing clause is dropped. Flags are merged without repeats; the score is the highest
/// part score, so the riskiest part is never averaged away.
async fn score_in_parts(
    provider: &Arc<dyn AiProvider>,
    scoring: &ExtractionResponse,
    contract_type: &ContractType,
) -> AppResult<crate::ai::RiskAssessmentResponse> {
    let budget = provider.risk_budget_bytes().await?;
    // Size each clause as it will really be written into the prompt: nested inside the pretty
    // printed extraction. A tenth is kept back for the estimate being a little low.
    let empty = {
        let mut e = scoring.clone();
        e.clauses.clear();
        serde_json::to_string_pretty(&e).map(|j| j.len()).unwrap_or(0)
    };
    let size_of = |c: &crate::ai::ExtractedClause| {
        let mut one = scoring.clone();
        one.clauses = vec![c.clone()];
        serde_json::to_string_pretty(&one).map(|j| j.len()).unwrap_or(0).saturating_sub(empty) + 2
    };
    let parts = split_clauses(&scoring.clauses, budget.map(|b| b / 10 * 9), size_of);
    if parts.len() <= 1 {
        return provider.score_risk(scoring, contract_type).await;
    }
    let mut merged: Option<crate::ai::RiskAssessmentResponse> = None;
    let mut summaries: Vec<String> = Vec::new();
    for part in parts {
        let mut piece = scoring.clone();
        piece.clauses = part;
        // The part is not the whole contract: the prompt tells the model not to report anything missing.
        if let Some(c) = piece.coverage.as_mut() {
            c.complete = false;
        }
        let mut r = provider.score_risk(&piece, contract_type).await?;
        r.flags.retain(|f| !risk_rules::claims_missing(&f.description));
        if !r.summary.trim().is_empty() {
            summaries.push(r.summary.trim().to_string());
        }
        match merged.as_mut() {
            None => merged = Some(r),
            Some(m) => {
                m.overall_score = m.overall_score.max(r.overall_score);
                for f in r.flags {
                    let dup = m.flags.iter().any(|x| x.description.to_lowercase() == f.description.to_lowercase());
                    if !dup {
                        m.flags.push(f);
                    }
                }
            }
        }
    }
    let mut m = merged.ok_or_else(|| AppError::AiProvider("No clauses to score".to_string()))?;
    m.risk_level = if m.overall_score <= 33 { "low" } else if m.overall_score <= 66 { "medium" } else { "high" }.to_string();
    m.summary = summaries.join(" ");
    Ok(m)
}

/// Group clauses so that each group's JSON fits `budget` bytes. One oversize clause gets a group
/// of its own and will be refused honestly by the guard.
fn split_clauses(
    clauses: &[crate::ai::ExtractedClause],
    budget: Option<usize>,
    size_of: impl Fn(&crate::ai::ExtractedClause) -> usize,
) -> Vec<Vec<crate::ai::ExtractedClause>> {
    let Some(budget) = budget else { return vec![clauses.to_vec()] };
    let mut parts: Vec<Vec<crate::ai::ExtractedClause>> = Vec::new();
    let mut used = 0usize;
    for c in clauses {
        let size = size_of(c);
        if parts.last().is_none() || used + size > budget {
            parts.push(Vec::new());
            used = 0;
        }
        parts.last_mut().expect("a part exists").push(c.clone());
        used += size;
    }
    if parts.is_empty() {
        parts.push(Vec::new());
    }
    parts
}

/// What the review screen needs: a check for every stored clause, and the clause types the
/// contract kind is expected to have.
#[derive(serde::Serialize)]
pub struct ClauseReview {
    pub checks: Vec<verify::ClauseCheck>,
    pub expected_types: Vec<String>,
}

pub fn clause_review(conn: &rusqlite::Connection, document_id: &str, extraction_id: &str) -> AppResult<ClauseReview> {
    let ext = extractions::get_by_id(conn, extraction_id)?;
    let extraction: ExtractionResponse = serde_json::from_str(&ext.extracted_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse stored extraction: {e}")))?;
    let (read_pages, _) = pages_to_read(conn, document_id)?;
    let expected_types = ext
        .contract_type
        .parse::<ContractType>()
        .map(|ct| crate::ai::prompts::expected_clause_types(&ct).iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    Ok(ClauseReview { checks: verify::check_clauses(&read_pages, &extraction.clauses), expected_types })
}

pub async fn run_full_analysis(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
) -> AppResult<(extractions::Extraction, risk_assessments::RiskAssessment)> {
    let extraction = run_extraction(db, provider.clone(), document_id).await?;
    let risk = run_risk_assessment(db, provider, document_id, &extraction.id).await?;
    Ok((extraction, risk))
}
