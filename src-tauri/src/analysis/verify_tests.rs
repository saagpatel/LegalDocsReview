//! Quotes against the contract, from the PDF to the finished analysis.

use std::sync::Mutex;

use super::*;
use crate::ai::{ComparisonResponse, ExtractedClause, RiskAssessmentResponse};
use crate::analysis::verify::{check_clauses, is_confirmed};
use crate::quote_match::Lookup;
use crate::testsupport::{ingest, synth};

fn clause(clause_type: &str, text: &str) -> ExtractedClause {
    ExtractedClause { clause_type: clause_type.into(), title: clause_type.replace('_', " "), text: text.into(), section_reference: None, importance: "medium".into() }
}

fn planted_fakes(text: &str) -> Vec<String> {
    let mut out = vec!["The Tenant shall keep exactly seven goldfish in the lobby at all times of year.".to_string()];
    if let Some(at) = text.find(|c: char| c.is_ascii_digit()) {
        let digit = if text[at..].starts_with('9') { "1".to_string() } else { (text.as_bytes()[at] - b'0' + 1).to_string() };
        out.push(format!("{}{digit}{}", &text[..at], &text[at + 1..]));
    }
    for (from, to) in [(" shall not ", " shall "), (" shall ", " may "), (" may ", " must ")] {
        if text.contains(from) {
            out.push(text.replacen(from, to, 1));
            break;
        }
    }
    out
}

/// Ten made-up contracts, laid out and passed through the real PDF reader, with sentences running
/// over page edges and words broken at line ends. Every true quote is found, every fake is not.
#[test]
fn ten_contracts_every_true_quote_is_confirmed_and_no_planted_fake_is() {
    let db = Database::in_memory().unwrap();
    let (mut quotes, mut fakes) = (0, 0);
    for (n, contract) in synth::ten().iter().enumerate() {
        let id = ingest(&db, &format!("ten{n}"), &synth::layout(contract, 46 + n * 3, 30), contract.kind);
        let (pages, _) = pages_to_read(&db.conn.lock().unwrap(), &id).unwrap();
        assert!(pages.len() >= 2, "contract {n} should run over a page edge");
        for (kind, text) in &contract.clauses {
            for quote in [text.clone(), text.replace('\'', "\u{2019}"), text.trim_end_matches('.').to_string(), text.replace(' ', "  ")] {
                quotes += 1;
                assert!(is_confirmed(&check_clauses(&pages, &[clause(kind, &quote)])[0]), "contract {n}, {kind}: {quote}");
            }
            for fake in planted_fakes(text) {
                fakes += 1;
                assert!(!is_confirmed(&check_clauses(&pages, &[clause(kind, &fake)])[0]), "contract {n}, {kind}: {fake}");
            }
        }
    }
    assert_eq!((quotes, fakes), (400, 227));
}

/// Returns the clauses it was given and remembers what it was asked to score.
struct Scripted {
    clauses: Vec<ExtractedClause>,
    scored: Mutex<Vec<ExtractionResponse>>,
    /// Leaves out of every flag whether it is about something missing.
    unsaid: bool,
}

#[async_trait::async_trait]
impl AiProvider for Scripted {
    fn name(&self) -> &str { "scripted" }
    async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
        Ok(ExtractionResponse {
            parties: vec![],
            effective_date: None,
            termination_date: None,
            clauses: self.clauses.clone(),
            contract_type: "lease".into(),
            raw_json: String::new(),
            coverage: None,
            unconfirmed_types: vec![],
        })
    }
    async fn score_risk(&self, e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
        self.scored.lock().unwrap().push(e.clone());
        let flag = |description: &str, about_absence: Option<bool>| RiskFlag { about_absence: about_absence.filter(|_| !self.unsaid), category: "other".into(), severity: "high".into(), description: description.into(), clause_reference: None, suggestion: None };
        Ok(RiskAssessmentResponse {
            overall_score: 5 * e.clauses.len() as i32,
            risk_level: "low".into(),
            flags: vec![flag("No governing law clause found.", Some(true)), flag("The insurance clause is missing.", Some(true))],
            summary: "Fine.".into(),
        })
    }
    async fn compare_documents(&self, _a: &str, _b: &str, _c: &ContractType) -> AppResult<ComparisonResponse> { unreachable!() }
    async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
}

fn scripted(clauses: Vec<ExtractedClause>) -> Arc<Scripted> {
    Arc::new(Scripted { clauses, scored: Mutex::new(vec![]), unsaid: false })
}

const FAKE_LAW: &str = "This Lease is governed by the laws of the Kingdom of Atlantis.";
const FAKE_INSURANCE: &str = "The Tenant shall insure the premises against meteor strikes for ten million dollars.";

#[tokio::test]
async fn a_clause_that_is_not_confirmed_moves_no_score_and_raises_no_missing_flag() {
    let db = Database::in_memory().unwrap();
    let lease = &synth::ten()[0];
    let id = ingest(&db, "fakes", &synth::layout(lease, 55, 30), "lease");
    let mut clauses: Vec<ExtractedClause> = lease
        .clauses
        .iter()
        .map(|(kind, text)| match kind.as_str() {
            "governing_law" => clause(kind, FAKE_LAW),
            "insurance_requirements" => clause(kind, FAKE_INSURANCE),
            _ => clause(kind, text),
        })
        .collect();
    // A second, invented clause of a type that also has a true one.
    clauses.push(clause("use_restrictions", "The Tenant shall never whistle in the hallway."));
    let provider = scripted(clauses);

    let (ext, risk) = run_full_analysis(&db, provider.clone(), &id).await.unwrap();

    let scored = provider.scored.lock().unwrap()[0].clone();
    assert_eq!(scored.clauses.len(), 8, "the scorer sees confirmed clauses only");
    assert_eq!(scored.unconfirmed_types, vec!["insurance_requirements", "governing_law"]);
    assert_eq!((risk.overall_score, risk.risk_level.as_str()), (40, "low"));
    assert_eq!(risk.unconfirmed_clauses, Some(3));
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.is_empty(), "no missing flag from the model or from the rules: {flags:?}");
    let left_out: Vec<RiskFlag> = serde_json::from_str(risk.left_out_flags.as_deref().unwrap()).unwrap();
    assert_eq!(left_out.len(), 2, "what was left out is kept for the report");
    let summary = risk.summary.unwrap();
    assert!(summary.starts_with("3 of 11 clauses are not confirmed") && summary.ends_with("after that.\n\nFine."), "{summary}");
    assert!(summary.contains("insurance requirements, governing law, use restrictions"), "{summary}");
    let stored: ExtractionResponse = serde_json::from_str(&ext.extracted_data).unwrap();
    assert_eq!(stored.clauses.len(), 11, "nothing is thrown away");
}

/// A flag that did not say whether it is about something missing stays, and a high one still lifts
/// the score, although a clause is not confirmed.
#[tokio::test]
async fn a_high_flag_that_is_kept_still_lifts_the_score() {
    let db = Database::in_memory().unwrap();
    let id = ingest(&db, "high", &synth::layout(&synth::ten()[0], 55, 30), "lease");
    let mut clauses: Vec<ExtractedClause> = synth::ten()[0].clauses.iter().map(|(kind, text)| clause(kind, text)).collect();
    clauses.last_mut().unwrap().text = FAKE_LAW.into();
    let provider = Arc::new(Scripted { unsaid: true, ..Arc::try_unwrap(scripted(clauses)).ok().unwrap() });
    let (_, risk) = run_full_analysis(&db, provider, &id).await.unwrap();
    assert_eq!((risk.overall_score, risk.risk_level.as_str(), risk.unconfirmed_clauses), (67, "high", Some(1)));
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags[0].description.ends_with(risk_rules::UNCONFIRMED_NOTE), "{flags:?}");
    assert!(risk.left_out_flags.is_none());
}

#[tokio::test]
async fn with_no_quote_confirmed_there_is_no_score_and_the_document_says_why() {
    let db = Database::in_memory().unwrap();
    let id = ingest(&db, "none", &synth::layout(&synth::ten()[0], 55, 30), "lease");
    let provider = scripted(vec![clause("governing_law", FAKE_LAW)]);
    let error = run_full_analysis(&db, provider.clone(), &id).await.unwrap_err();
    assert!(error.to_string().contains("None of the 1 quotes"), "{error}");
    assert!(provider.scored.lock().unwrap().is_empty());
    let conn = db.conn.lock().unwrap();
    let doc = documents::get_by_id(&conn, &id).unwrap();
    assert_eq!(doc.processing_status, "extracted");
    assert_eq!(doc.error_message, Some(error.to_string()));
    assert!(risk_assessments::get_by_document(&conn, &id).unwrap().is_empty());
}

/// The check compares words. A true sentence under the wrong type is still in the contract.
#[tokio::test]
async fn a_true_quote_under_the_wrong_type_is_confirmed_and_on_a_page_with_little_text_too() {
    let db = Database::in_memory().unwrap();
    let lines = vec![vec!["The Tenant shall pay rent of 900 dollars each month.".to_string()], vec!["No pets allowed.".to_string()]];
    let id = ingest(&db, "thin", &lines, "lease");
    let (pages, _) = pages_to_read(&db.conn.lock().unwrap(), &id).unwrap();
    let checks = check_clauses(&pages, &[clause("governing_law", "rent of 900 dollars each month"), clause("use_restrictions", "No pets allowed")]);
    let page = |check: &Lookup| match check {
        Lookup::Found(place) => place.spans[0].page,
        other => panic!("{other:?}"),
    };
    assert_eq!((page(&checks[0]), page(&checks[1])), (1, 2));
}
