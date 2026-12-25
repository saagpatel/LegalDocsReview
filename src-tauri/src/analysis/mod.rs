mod risk_rules;
pub(crate) mod reading;

use std::sync::Arc;
use std::time::Instant;

use crate::ai::{AiProvider, ContractType, ExtractionResponse};
use crate::db::{Database, documents, extractions, pages, risk_assessments};
use crate::error::{AppError, AppResult};

/// Fill in the stored pages of an older document before a reading starts. The PDF is read with
/// the database lock free, and a failure only means the reading falls back to the whole text.
pub(crate) async fn backfill_pages(db: &Database, document_id: &str) {
    if let Err(e) = pages::ensure(db, document_id).await {
        log::warn!("pages: document {document_id}: not stored ({})", pages::error_kind(&e));
    }
}

/// The stored pages of a document. One that has none (its PDF is gone or could not be read) falls
/// back to the whole text, without page numbers.
pub(crate) fn pages_to_read(conn: &rusqlite::Connection, document_id: &str) -> AppResult<(Vec<reading::ReadPage>, String)> {
    let doc = documents::get_by_id(conn, document_id)?;
    let stored = pages::list(conn, document_id)?;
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
    backfill_pages(db, document_id).await;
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
            // The text is still there, so the document goes back to "extracted" (Analyze stays
            // available, for example after choosing a larger model) and keeps the message.
            documents::update_status(&conn, document_id, "extracted", Some(&e.to_string()))?;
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

    let mut risk_result = provider.score_risk(&extraction, &contract_type).await?;

    if !complete {
        risk_rules::label_missing_claims(&mut risk_result.flags);
        let line = extraction
            .coverage
            .as_ref()
            .map(|c| c.line())
            .unwrap_or_else(|| "How much was read is not recorded".to_string());
        risk_result.summary = format!(
            "{}. The score and this summary cover only what was read. {}",
            line.trim_end_matches('.'),
            risk_result.summary
        );
    }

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

pub async fn run_full_analysis(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
) -> AppResult<(extractions::Extraction, risk_assessments::RiskAssessment)> {
    let extraction = run_extraction(db, provider.clone(), document_id).await?;
    let risk = run_risk_assessment(db, provider, document_id, &extraction.id).await?;
    Ok((extraction, risk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::OllamaProvider;
    use crate::testsupport::mock_ollama::MockOllama;

    #[tokio::test]
    async fn a_refused_analysis_leaves_the_document_ready_to_analyze_again() {
        let db = Database::in_memory().unwrap();
        let id = {
            let conn = db.conn.lock().unwrap();
            let doc = documents::insert(
                &conn,
                &documents::CreateDocument {
                    filename: "lease.pdf".into(),
                    original_path: "lease.pdf".into(),
                    stored_path: "lease.pdf".into(),
                    file_hash: "h".into(),
                    file_size: 1,
                    contract_type: "lease".into(),
                },
            )
            .unwrap();
            documents::update_text(&conn, &doc.id, "A short lease.", 1).unwrap();
            doc.id
        };
        // A model whose context is smaller than the reply allowance refuses every call.
        let tiny = MockOllama::start(Some(2048), Arc::new(|_| String::new()));
        let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(tiny.url.clone(), "m".into()));
        let err = run_extraction(&db, provider, &id).await.unwrap_err();
        let conn = db.conn.lock().unwrap();
        let doc = documents::get_by_id(&conn, &id).unwrap();
        assert_eq!(doc.processing_status, "extracted", "Analyze must stay available");
        assert_eq!(doc.error_message.as_deref(), Some(err.to_string().as_str()));
    }

    // ---- the risk step on a part reading ----

    use crate::ai::{ComparisonResponse, Coverage, RiskAssessmentResponse, RiskFlag};

    struct RiskFake;

    #[async_trait::async_trait]
    impl AiProvider for RiskFake {
        fn name(&self) -> &str { "fake" }
        async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
            let flag = |d: &str| RiskFlag {
                category: "other".into(),
                severity: "medium".into(),
                description: d.into(),
                clause_reference: None,
                suggestion: None,
            };
            Ok(RiskAssessmentResponse {
                overall_score: 40,
                risk_level: "medium".into(),
                flags: vec![
                    flag("There is no indemnification clause."),
                    flag("Tenant defaults after one missing payment."),
                    flag("Late fees are 10 percent a month."),
                ],
                summary: "Looks ordinary.".into(),
            })
        }
        async fn compare_documents(&self, _a: &str, _b: &str, _c: &ContractType) -> AppResult<ComparisonResponse> { unreachable!() }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    fn stored_extraction(db: &Database, coverage: Option<Coverage>) -> (String, String) {
        let conn = db.conn.lock().unwrap();
        let doc = documents::insert(
            &conn,
            &documents::CreateDocument {
                filename: "lease.pdf".into(),
                original_path: "lease.pdf".into(),
                stored_path: "lease.pdf".into(),
                file_hash: "h".into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap();
        let data = ExtractionResponse {
            parties: vec![],
            effective_date: None,
            termination_date: None,
            clauses: vec![],
            contract_type: "lease".into(),
            raw_json: String::new(),
            coverage,
            unconfirmed_types: vec![],
        };
        let ext = extractions::insert(
            &conn,
            &extractions::CreateExtraction {
                document_id: doc.id.clone(),
                ai_provider: "fake".into(),
                ai_model: None,
                contract_type: "lease".into(),
                extracted_data: serde_json::to_string(&data).unwrap(),
                confidence_score: None,
                processing_time_ms: None,
            },
        )
        .unwrap();
        (doc.id, ext.id)
    }

    fn coverage(complete: bool) -> Coverage {
        Coverage {
            page_count: 10,
            read_pages: if complete { (1..=10).collect() } else { vec![1, 2, 3] },
            windows_total: 2,
            windows_ok: if complete { 2 } else { 1 },
            paged: true,
            complete,
            empty_pages: vec![],
            split_edges: vec![],
        }
    }

    #[tokio::test]
    async fn on_a_part_reading_nothing_is_deleted_wording_only_labels_and_the_summary_says_so() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, Some(coverage(false)));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        let text: Vec<&str> = flags.iter().map(|f| f.description.as_str()).collect();
        assert_eq!(text.len(), 3, "no flag is deleted, and no rule flag is added: {text:?}");
        assert!(text[0].starts_with(risk_rules::PART_PREFIX));
        assert!(text[1].starts_with(risk_rules::PART_PREFIX), "wording cannot tell a real risk from an absence");
        assert_eq!(text[2], "Late fees are 10 percent a month.");
        let summary = ra.summary.unwrap();
        assert!(summary.starts_with("Read pages 1-3 of 10."), "{summary}");
        assert!(summary.contains("cover only what was read"));
    }

    #[tokio::test]
    async fn a_result_without_coverage_counts_as_a_part_reading() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, None);
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        assert_eq!(flags.len(), 3);
        assert!(ra.summary.unwrap().starts_with("How much was read is not recorded."));
    }

    #[tokio::test]
    async fn a_whole_reading_keeps_flags_unlabelled_and_adds_the_rule_flags() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, Some(coverage(true)));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        assert!(flags.iter().all(|f| !f.description.starts_with(risk_rules::PART_PREFIX)));
        assert!(flags.len() > 3, "the lease has no clauses, so the rule flags are added: {}", flags.len());
        assert_eq!(ra.summary.as_deref(), Some("Looks ordinary."));
    }
}
