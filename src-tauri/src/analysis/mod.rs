pub(crate) mod risk_rules;
pub(crate) mod reading;
pub(crate) mod compare;
pub(crate) mod verify;
#[cfg(test)]
mod verify_tests;
#[cfg(test)]
mod reading_flow_tests;

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use crate::ai::{level_of, AiProvider, ContractType, ExtractionResponse, RiskFlag};
use crate::db::{Database, documents, extractions, pages, risk_assessments};
use crate::error::{AppError, AppResult};
use crate::quote_match::Lookup;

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
    let complete = extraction.coverage.as_ref().is_some_and(|c| c.is_whole());

    // Check every quote against the contract. A clause whose quote is not in the text stays in the
    // result as present but not confirmed: the built-in rules do not call it missing, and the model
    // that scores is told its type only. A flag that model raises about it all the same counts.
    backfill_pages(db, document_id).await;
    let (read_pages, _) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        pages_to_read(&conn, document_id)?
    };
    let checks = verify::check_clauses(&read_pages, &extraction.clauses);
    let seen = verify::confirmed_only(&extraction, &checks);
    let total = extraction.clauses.len();
    let unconfirmed = total - seen.clauses.len();
    if total > 0 && seen.clauses.is_empty() {
        let other_mark = if checks.iter().any(|k| matches!(k, Lookup::OtherMark(_))) { format!(" Some of the words {}", verify::OTHER_MARK) } else { String::new() };
        let error = AppError::Validation(format!(
            "None of the {total} quotes the model gave could be confirmed in the contract, so no score was made.{other_mark} The clauses are listed, but look for each in the contract before you rely on it. Try again or use another model."
        ));
        let conn = db.conn.lock().expect("db lock poisoned");
        documents::update_status(&conn, document_id, "extracted", Some(&error.to_string()))?;
        return Err(error);
    }

    let mut risk_result = match provider.score_risk(&seen, &contract_type).await {
        Ok(result) => result,
        Err(e) => {
            let conn = db.conn.lock().expect("db lock poisoned");
            documents::update_status(&conn, document_id, "extracted", Some(&e.to_string()))?;
            return Err(e);
        }
    };
    let mut left_out_flags: Vec<RiskFlag> = Vec::new();

    if !complete {
        left_out_flags = risk_rules::limit_to_part_reading(&mut risk_result.flags);
        let left_out = left_out_flags.len();
        let thin_only = extraction.coverage.as_ref().is_some_and(|c| c.complete && c.every_part_answered() && !c.thin_pages.is_empty());
        let line = extraction
            .coverage
            .as_ref()
            .map(|c| c.line())
            .unwrap_or_else(|| "How much was read is not recorded".to_string());
        risk_result.summary = format!(
            "{}. {}{} {}",
            line.trim_end_matches('.'),
            if thin_only {
                "The score and this summary may miss what is on the pages with very little text."
            } else {
                "The score and this summary cover only what was read."
            },
            if left_out == 0 { String::new() } else { format!(" {left_out} flag(s) about something missing were left out, because some of the contract could not be read.") },
            risk_result.summary
        );
    }

    if unconfirmed > 0 {
        risk_rules::note_unconfirmed(&mut risk_result.flags, &seen.unconfirmed_types);
        let titles: Vec<String> = extraction
            .clauses
            .iter()
            .zip(&checks)
            .filter(|(_, k)| !verify::is_confirmed(k))
            .map(|(c, _)| c.title.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // Words that stand there must not be called missing.
        let other_marks = checks.iter().filter(|k| matches!(k, Lookup::OtherMark(_))).count();
        let other_mark = if other_marks == 0 { String::new() } else { format!(" The words of {other_marks} of them {}", verify::OTHER_MARK) };
        // A paragraph of its own, so that the report can tell it from the model's summary.
        risk_result.summary = format!(
            "{unconfirmed} of {total} clauses are not confirmed (their quote was not found in the contract, is too short to check or has another mark beside it): {}.{other_mark} The model did not see them when it gave the score.\n\n{}",
            titles.join(", "),
            risk_result.summary
        );
    }

    // Apply rule-based risk checks. They look at every clause, confirmed or not.
    let rule_flags = risk_rules::apply_rules(&extraction, &contract_type, complete);
    risk_result.flags.extend(rule_flags);

    // Recalculate score if rule-based flags bumped severity
    if risk_result.flags.iter().any(|f| f.severity == "high") && risk_result.overall_score < 67 {
        risk_result.overall_score = 67;
    }
    risk_result.risk_level = level_of(risk_result.overall_score, &risk_result.risk_level).to_string();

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
            left_out_flags: if left_out_flags.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&left_out_flags).map_err(AppError::Json)?)
            },
            unconfirmed_clauses: unconfirmed as i32,
            summary: Some(risk_result.summary),
            ai_provider: provider.name().to_string(),
        },
    )?;

    documents::update_status(&conn, document_id, "analyzed", None)?;

    Ok(ra)
}

/// The clauses of one stored reading checked against the contract, with the text the ranges point
/// into, so the screen can never highlight a range in another version of the text.
#[derive(serde::Serialize)]
pub struct ClauseChecks {
    pub pages: Vec<pages::PageRow>,
    pub checks: Vec<verify::ShownCheck>,
}

pub async fn clause_checks(db: &Database, extraction_id: &str) -> AppResult<ClauseChecks> {
    let stored = extractions::get_by_id(&db.conn.lock().expect("db lock poisoned"), extraction_id)?;
    let extraction: ExtractionResponse = serde_json::from_str(&stored.extracted_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse stored extraction: {e}")))?;
    backfill_pages(db, &stored.document_id).await;
    let (read_pages, _) = pages_to_read(&db.conn.lock().expect("db lock poisoned"), &stored.document_id)?;
    Ok(ClauseChecks {
        checks: verify::check_clauses(&read_pages, &extraction.clauses).into_iter().map(verify::ShownCheck::from).collect(),
        pages: read_pages.into_iter().map(|p| pages::PageRow { page_number: p.number as i32, text: p.text }).collect(),
    })
}

/// The documents that are being analyzed. A second analysis of the same one could end first, and then
/// the older one would put its score, status or error over the newer.
static AT_WORK: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Holds a document until the analysis has ended, however it ends.
struct AtWork(String);

impl AtWork {
    fn on(document_id: &str) -> AppResult<Self> {
        if AT_WORK.lock().expect("at work lock poisoned").insert(document_id.to_string()) {
            Ok(Self(document_id.to_string()))
        } else {
            Err(AppError::Validation("This contract is being analyzed already. Wait until that is done.".into()))
        }
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        AT_WORK.lock().expect("at work lock poisoned").remove(&self.0);
    }
}

pub async fn run_full_analysis(
    db: &Database,
    provider: Arc<dyn AiProvider>,
    document_id: &str,
) -> AppResult<(extractions::Extraction, risk_assessments::RiskAssessment)> {
    let _at_work = AtWork::on(document_id)?;
    let extraction = run_extraction(db, provider.clone(), document_id).await?;
    let risk = run_risk_assessment(db, provider, document_id, &extraction.id).await?;
    Ok((extraction, risk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::OllamaProvider;
    use crate::testsupport::mock_ollama::MockOllama;

    fn insert_doc(conn: &rusqlite::Connection) -> String {
        documents::insert(
            conn,
            &documents::CreateDocument {
                filename: "lease.pdf".into(),
                original_path: "lease.pdf".into(),
                stored_path: "lease.pdf".into(),
                file_hash: "h".into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn a_refused_analysis_leaves_the_document_ready_to_analyze_again() {
        let db = Database::in_memory().unwrap();
        let id = {
            let conn = db.conn.lock().unwrap();
            let id = insert_doc(&conn);
            documents::update_text(&conn, &id, "A short lease.", 1).unwrap();
            id
        };
        let tiny = MockOllama::start(Some(2048), Arc::new(|_| String::new()));
        let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(tiny.url.clone(), "m".into()));
        let err = run_extraction(&db, provider, &id).await.unwrap_err();
        let conn = db.conn.lock().unwrap();
        let doc = documents::get_by_id(&conn, &id).unwrap();
        assert_eq!(doc.processing_status, "extracted", "Analyze must stay available");
        assert_eq!(doc.error_message.as_deref(), Some(err.to_string().as_str()));
    }

    use crate::ai::{Coverage, RiskAssessmentResponse, RiskFlag};

    struct RiskFake;

    #[async_trait::async_trait]
    impl AiProvider for RiskFake {
        fn name(&self) -> &str { "fake" }
        async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
            let flag = |d: &str, a: Option<bool>| RiskFlag { about_absence: a, category: "other".into(), severity: "medium".into(), description: d.into(), clause_reference: None, suggestion: None };
            Ok(RiskAssessmentResponse {
                overall_score: 40,
                risk_level: "medium".into(),
                flags: vec![
                    flag("There is no indemnification clause.", Some(true)),
                    flag("Tenant defaults after one missing payment.", Some(false)),
                    flag("Late fees are 10 percent a month.", None),
                ],
                summary: "Looks ordinary.".into(),
            })
        }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    fn stored_extraction(db: &Database, coverage: Option<Coverage>) -> (String, String) {
        let conn = db.conn.lock().unwrap();
        let doc = insert_doc(&conn);
        documents::update_text(&conn, &doc, "A short lease.", 1).unwrap();
        let data = serde_json::json!({
            "parties": [], "effective_date": null, "termination_date": null,
            "clauses": [{"clause_type": "other", "title": "Lease", "text": "A short lease.", "section_reference": null, "importance": "low"}],
            "contract_type": "lease", "raw_json": "", "coverage": coverage,
        });
        let ext = extractions::insert(
            &conn,
            &extractions::CreateExtraction {
                document_id: doc.clone(),
                ai_provider: "fake".into(),
                ai_model: None,
                contract_type: "lease".into(),
                extracted_data: data.to_string(),
                confidence_score: None,
                processing_time_ms: None,
            },
        )
        .unwrap();
        (doc, ext.id)
    }

    fn coverage(complete: bool) -> Coverage {
        let read_pages = if complete { (1..=10).collect() } else { vec![1, 2, 3] };
        Coverage { page_count: 10, read_pages, windows_total: 2, windows_ok: 2, paged: true, complete, empty_pages: vec![], split_edges: vec![], thin_pages: vec![], notes: vec![] }
    }

    const RENT: &str = "The Tenant shall pay the rent on the first day of each month.";

    /// Tries to start a second analysis while it reads, and again while it scores. Then it fails.
    struct StartsAnother {
        db: Arc<Database>,
        doc: String,
        refused: Mutex<Vec<String>>,
    }

    impl StartsAnother {
        async fn start(&self) {
            let error = run_full_analysis(&self.db, Arc::new(RiskFake), &self.doc).await.unwrap_err();
            self.refused.lock().unwrap().push(error.to_string());
        }
    }

    #[async_trait::async_trait]
    impl AiProvider for StartsAnother {
        fn name(&self) -> &str { "fake" }
        async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
            self.start().await;
            Ok(serde_json::from_value(serde_json::json!({
                "parties": [], "effective_date": null, "termination_date": null, "contract_type": "lease", "raw_json": "",
                "clauses": [{"clause_type": "rent_and_payment", "title": "Rent", "text": RENT, "section_reference": null, "importance": "high"}],
            }))?)
        }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
            self.start().await;
            Err(AppError::AiProvider("no score".into()))
        }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    #[tokio::test]
    async fn a_contract_is_analyzed_once_at_a_time_and_again_after_a_failure() {
        let db = Arc::new(Database::in_memory().unwrap());
        let (doc, _) = stored_extraction(&db, None);
        documents::update_text(&db.conn.lock().unwrap(), &doc, RENT, 1).unwrap();
        for _ in 0..2 {
            let provider = Arc::new(StartsAnother { db: db.clone(), doc: doc.clone(), refused: Mutex::default() });
            let error = run_full_analysis(&db, provider.clone(), &doc).await.unwrap_err();
            assert!(error.to_string().contains("no score"), "{error}");
            let refused = provider.refused.lock().unwrap().clone();
            assert_eq!(refused.len(), 2, "{refused:?}");
            assert!(refused.iter().all(|e| e.contains("being analyzed already")), "{refused:?}");
            let now = documents::get_by_id(&db.conn.lock().unwrap(), &doc).unwrap();
            assert!(now.error_message.unwrap().contains("no score"), "the refused one left no message");
        }
    }

    #[tokio::test]
    async fn on_a_part_reading_the_models_absence_flags_go_and_the_summary_says_what_was_read() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, Some(coverage(false)));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        let text: Vec<&str> = flags.iter().map(|f| f.description.as_str()).collect();
        assert_eq!(text.len(), 2, "the absence flag is dropped by its field, no rule flag is added: {text:?}");
        assert_eq!(text[0], "Tenant defaults after one missing payment.", "wording does not matter");
        assert!(text[1].ends_with(risk_rules::UNCHECKED_NOTE), "a flag without the field is labelled");
        let summary = ra.summary.unwrap();
        assert!(summary.starts_with("Read pages 1-3 of 10."), "{summary}");
        assert!(summary.contains("cover only what was read"));
        assert!(summary.contains("1 flag(s) about something missing were left out"), "{summary}");
    }

    #[tokio::test]
    async fn a_result_without_coverage_counts_as_a_part_reading() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, None);
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        assert_eq!(flags.len(), 2, "the absence flag goes, no rule flag is added");
        assert!(ra.summary.unwrap().starts_with("How much was read is not recorded."));
    }

    #[tokio::test]
    async fn a_whole_reading_keeps_flags_unlabelled_and_adds_the_rule_flags() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, Some(coverage(true)));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        assert!(flags.iter().all(|f| !f.description.ends_with(risk_rules::UNCHECKED_NOTE)));
        assert!(flags.len() > 3, "the lease names one clause of no known type, so the rule flags are added: {}", flags.len());
        assert_eq!(ra.summary.as_deref(), Some("Looks ordinary."));
    }

    #[tokio::test]
    async fn the_flags_left_out_of_a_part_reading_are_kept_for_the_report() {
        let db = Database::in_memory().unwrap();
        let (doc, ext) = stored_extraction(&db, Some(coverage(false)));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let left: Vec<RiskFlag> = serde_json::from_str(&ra.left_out_flags.unwrap()).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].description, "There is no indemnification clause.");
        // A whole reading leaves nothing out.
        let (doc, ext) = stored_extraction(&db, Some(coverage(true)));
        let whole = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        assert!(whole.left_out_flags.is_none());
    }

    #[tokio::test]
    async fn pages_with_very_little_text_make_a_complete_reading_a_part_reading() {
        // Every page was read, but some hold only a stamp and may be scans: no rule flags.
        let db = Database::in_memory().unwrap();
        let mut c = coverage(true);
        c.thin_pages = vec![2, 3];
        let (doc, ext) = stored_extraction(&db, Some(c));
        let ra = run_risk_assessment(&db, Arc::new(RiskFake), &doc, &ext).await.unwrap();
        let flags: Vec<RiskFlag> = serde_json::from_str(&ra.flags).unwrap();
        assert_eq!(flags.len(), 2, "the model's absence flag goes and no rule flag is added: {flags:?}");
        let summary = ra.summary.unwrap();
        assert!(summary.starts_with("Went through all 10 pages."), "{summary}");
        assert!(summary.contains("may miss what is on the pages with very little text"), "{summary}");
        assert!(!summary.contains("Read all"), "no contradiction with thin pages: {summary}");
    }

    /// Answers `answers` parts of a contract and is stopped at the next one.
    struct StoppedAfter {
        answers: usize,
        asked: std::sync::Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl AiProvider for StoppedAfter {
        fn name(&self) -> &str { "fake" }
        async fn text_budget_bytes(&self, _c: &ContractType) -> AppResult<Option<usize>> { Ok(Some(3000)) }
        async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            if *asked > self.answers {
                return Err(AppError::Stopped("Stopped by the test.".into()));
            }
            Ok(serde_json::from_value(serde_json::json!({
                "parties": [], "effective_date": null, "termination_date": null, "contract_type": "lease", "raw_json": "",
                "clauses": [{ "clause_type": "other", "title": "Lease", "text": "Example Lease Agreement", "section_reference": null, "importance": "low" }],
            }))?)
        }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
            Err(AppError::Stopped("Stopped at the score.".into()))
        }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    #[tokio::test]
    async fn a_stopped_reading_leaves_the_one_before_and_stores_only_the_message() {
        let db = Database::in_memory().unwrap();
        let id = crate::testsupport::ingest(&db, "stopped", &crate::testsupport::contracts::lease_lines(5, &[]), "lease");
        let stopped_after = |answers| Arc::new(StoppedAfter { answers, asked: Default::default() });
        let whole = run_extraction(&db, stopped_after(100), &id).await.unwrap();

        let provider = stopped_after(2);
        let error = run_full_analysis(&db, provider.clone(), &id).await.unwrap_err();
        assert!(matches!(error, AppError::Stopped(_)), "{error:?}");
        assert_eq!(*provider.asked.lock().unwrap(), 3, "no part is sent after the stop");
        let status = || {
            let doc = documents::get_by_id(&db.conn.lock().unwrap(), &id).unwrap();
            (doc.processing_status, doc.error_message.unwrap_or_default())
        };
        let stored = || extractions::list_by_document(&db.conn.lock().unwrap(), &id).unwrap();
        assert!(matches!(stored().as_slice(), [only] if only.id == whole.id), "the earlier reading is the only one");
        assert_eq!(status(), ("extracted".to_string(), "Stopped by the test.".to_string()));

        // Stopped after the whole contract was read: the reading is stored, and the message says why
        // there is no score.
        assert!(run_full_analysis(&db, stopped_after(100), &id).await.is_err());
        assert_eq!((stored().len(), status()), (2, ("extracted".to_string(), "Stopped at the score.".to_string())));
    }
}
