//! The text report. Plain function over already-checked data, so it can be tested without Tauri.

use std::sync::Arc;

use crate::ai::{prompts, AiProvider, ContractType, ExtractionResponse, RiskAssessmentResponse, RiskFlag};
use crate::analysis::verify::{self, ClauseCheck};
use crate::db::{extractions, risk_assessments, Database};
use crate::error::{AppError, AppResult};

/// Build the text report for a document from its latest analysis. The summary writer sees only
/// the confirmed clauses, so an invented quote is never repeated in the summary.
pub async fn compose_report(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
) -> AppResult<String> {
    let (extraction_data, risk_data, read_pages) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let exts = extractions::list_by_document(&conn, document_id)?;
        let ext = exts
            .first()
            .ok_or_else(|| AppError::NotFound("No extraction found. Run analysis first.".to_string()))?;
        let risks = risk_assessments::get_by_document(&conn, document_id)?;
        let risk = risks
            .first()
            .ok_or_else(|| AppError::NotFound("No risk assessment found. Run analysis first.".to_string()))?;
        let (pages, _) = super::pages_to_read(&conn, document_id)?;
        (ext.extracted_data.clone(), risk.clone(), pages)
    };
    let extraction: ExtractionResponse = serde_json::from_str(&extraction_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse extraction: {e}")))?;
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk_data.flags).unwrap_or_default();
    let risk = RiskAssessmentResponse {
        overall_score: risk_data.overall_score,
        risk_level: risk_data.risk_level.clone(),
        flags,
        summary: risk_data.summary.clone().unwrap_or_default(),
    };

    let checks = verify::check_clauses(&read_pages, &extraction.clauses);
    let mut for_summary = extraction.clone();
    for_summary.clauses = extraction
        .clauses
        .iter()
        .zip(&checks)
        .filter(|(_, k)| k.confirmed)
        .map(|(c, _)| c.clone())
        .collect();
    for_summary.raw_json = String::new();
    // The summary needs the gist of each clause, not every word: clip long quotes so a long
    // contract does not overflow the model.
    for c in for_summary.clauses.iter_mut() {
        if c.text.chars().count() > 240 {
            c.text = c.text.chars().take(240).collect::<String>() + "...";
        }
    }
    let summary = provider.generate_summary(&for_summary, &risk).await?;
    Ok(build_report_content(&extraction, &checks, &risk, &summary))
}

pub fn coverage_line(extraction: &ExtractionResponse) -> String {
    match &extraction.coverage {
        Some(c) => c.line(),
        None => "Coverage unknown".to_string(),
    }
}

fn state_line(check: Option<&ClauseCheck>) -> String {
    match check {
        Some(c) if c.confirmed => {
            let pages = c.pages();
            if pages.is_empty() {
                "In the contract".to_string()
            } else if pages.len() == 1 {
                format!("In the contract (page {})", pages[0])
            } else {
                format!(
                    "In the contract (pages {})",
                    pages.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")
                )
            }
        }
        _ => "Not confirmed: this quote was not found in the contract text".to_string(),
    }
}

pub fn build_report_content(
    extraction: &ExtractionResponse,
    checks: &[ClauseCheck],
    risk: &RiskAssessmentResponse,
    summary: &str,
) -> String {
    let mut content = String::new();
    content.push_str("═══════════════════════════════════════════════════\n");
    content.push_str("        LEGAL DOCUMENT REVIEW REPORT\n");
    content.push_str("═══════════════════════════════════════════════════\n\n");

    content.push_str(&format!("{}\n", coverage_line(extraction)));
    let confirmed = checks.iter().filter(|c| c.confirmed).count();
    content.push_str(&format!(
        "Quotes checked against the contract: {} of {} found\n\n",
        confirmed,
        extraction.clauses.len()
    ));

    for note in &extraction.skipped {
        content.push_str(&format!("Note: {note}\n"));
    }
    if !extraction.skipped.is_empty() {
        content.push('\n');
    }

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
    for (i, clause) in extraction.clauses.iter().enumerate() {
        let ref_str = clause.section_reference.as_deref().unwrap_or("N/A");
        content.push_str(&format!(
            "\n[{}] {} (Ref: {})\n  Importance: {}\n  Status: {}\n  Text: {}\n",
            clause.clause_type.to_uppercase(),
            clause.title,
            ref_str,
            clause.importance,
            state_line(checks.get(i)),
            clause.text
        ));
    }
    content.push('\n');

    // Types never returned. Only a full reading may say they were not found.
    if let Ok(ct) = extraction.contract_type.parse::<ContractType>() {
        let complete = extraction.coverage.as_ref().is_some_and(|c| c.complete);
        let absent: Vec<&str> = prompts::expected_clause_types(&ct)
            .iter()
            .copied()
            .filter(|t| !extraction.clauses.iter().any(|c| c.clause_type == *t))
            .collect();
        if !absent.is_empty() {
            if complete {
                content.push_str("Not found in the contract: ");
            } else {
                content.push_str("Not read, so nothing is said about: ");
            }
            content.push_str(&absent.iter().map(|t| t.replace('_', " ")).collect::<Vec<_>>().join(", "));
            content.push_str("\n\n");
        }
    }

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

    content.push_str("\n═══════════════════════════════════════════════════\n");
    content.push_str("Generated by Legal Document Review Assistant\n");
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{Coverage, RiskAssessmentResponse};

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
            skipped: vec![],
        }
    }

    fn risk() -> RiskAssessmentResponse {
        RiskAssessmentResponse { overall_score: 10, risk_level: "low".into(), flags: vec![], summary: String::new() }
    }

    #[test]
    fn the_report_opens_with_the_coverage_line() {
        let full = Coverage { page_count: 40, read_pages: vec![], windows_total: 2, windows_ok: 2, paged: true, complete: true, empty_pages: vec![] };
        let part = Coverage { read_pages: vec![1, 2, 3], complete: false, ..full.clone() };
        let a = build_report_content(&extraction(Some(full)), &[], &risk(), "s");
        let b = build_report_content(&extraction(Some(part)), &[], &risk(), "s");
        let c = build_report_content(&extraction(None), &[], &risk(), "s");
        assert!(a.contains("\nRead all 40 pages\n"));
        assert!(b.contains("\nRead pages 1-3 of 40\n"));
        assert!(c.contains("\nCoverage unknown\n"));
        assert!(a.find("Read all 40 pages").unwrap() < a.find("EXECUTIVE SUMMARY").unwrap());
        // With no coverage recorded, nothing is called missing.
        assert!(!c.contains("Not found in the contract"));
        assert!(c.contains("Not read, so nothing is said about"));
    }
}
