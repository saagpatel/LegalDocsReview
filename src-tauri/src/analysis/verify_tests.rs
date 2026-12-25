//! Quotes against the contract, from the PDF to the finished analysis.

use std::sync::Mutex;

use super::*;
use crate::ai::{ExtractedClause, RiskAssessmentResponse};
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
    /// Whether the model calls the clause for the governing law missing, and what it then says about
    /// the flag being about something missing.
    calls_missing: Option<Option<bool>>,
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
        let flag = |about_absence| RiskFlag { about_absence, category: "other".into(), severity: "high".into(), description: "No governing law clause found.".into(), clause_reference: None, suggestion: None };
        Ok(RiskAssessmentResponse {
            overall_score: 5 * e.clauses.len() as i32,
            risk_level: "low".into(),
            flags: self.calls_missing.map(flag).into_iter().collect(),
            summary: "Fine.".into(),
        })
    }
    async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
}

fn scripted(clauses: Vec<ExtractedClause>) -> Arc<Scripted> {
    Arc::new(Scripted { clauses, scored: Mutex::new(vec![]), calls_missing: None })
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
    assert_eq!((risk.overall_score, risk.risk_level.as_str()), (40, "medium"), "the level goes with the score");
    assert_eq!(risk.unconfirmed_clauses, Some(3));
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.is_empty(), "the rules call none of them missing: {flags:?}");
    let summary = risk.summary.unwrap();
    assert!(summary.starts_with("3 of 11 clauses are not confirmed") && summary.ends_with("when it gave the score.\n\nFine."), "{summary}");
    assert!(summary.contains("insurance requirements, governing law, use restrictions"), "{summary}");
    let stored: ExtractionResponse = serde_json::from_str(&ext.extracted_data).unwrap();
    assert_eq!(stored.clauses.len(), 11, "nothing is thrown away");
}

/// Words with an open box in front are unconfirmed, but nobody says that they are missing.
#[tokio::test]
async fn words_beside_another_mark_are_not_called_missing_in_the_summary() {
    let db = Database::in_memory().unwrap();
    let id = ingest(&db, "marks", &[vec!["The Tenant shall pay rent of 900 dollars each month.".to_string(), "[ ] The Landlord pays for all repairs.".to_string()]], "lease");
    let provider = scripted(vec![clause("rent_and_payment", "rent of 900 dollars each month"), clause("maintenance_and_repairs", "The Landlord pays for all repairs.")]);
    let (ext, risk) = run_full_analysis(&db, provider, &id).await.unwrap();
    let summary = risk.summary.unwrap();
    assert!(summary.starts_with("1 of 2 clauses are not confirmed") && summary.contains("The words of 1 of them stand in the contract, but a mark beside them"), "{summary}");
    let shown = clause_checks(&db, &ext.id).await.unwrap().checks;
    assert_eq!((shown[1].state, shown[1].spans[0].page), ("other_mark", 1));

    let only = scripted(vec![clause("maintenance_and_repairs", "The Landlord pays for all repairs.")]);
    let error = run_full_analysis(&db, only, &id).await.unwrap_err().to_string();
    assert!(error.contains("None of the 1 quotes") && error.contains("a mark beside them"), "{error}");
}

/// When the model calls an unconfirmed clause missing all the same, its flag stays, says what it may
/// be about, and lifts the score like any other high flag.
#[tokio::test]
async fn a_flag_about_an_unconfirmed_clause_stays_with_a_note_and_counts() {
    for absence in [Some(true), None] {
        let db = Database::in_memory().unwrap();
        let id = ingest(&db, "high", &synth::layout(&synth::ten()[0], 55, 30), "lease");
        let mut clauses: Vec<ExtractedClause> = synth::ten()[0].clauses.iter().map(|(kind, text)| clause(kind, text)).collect();
        clauses.last_mut().unwrap().text = FAKE_LAW.into();
        let provider = Arc::new(Scripted { calls_missing: Some(absence), ..Arc::try_unwrap(scripted(clauses)).ok().unwrap() });
        let (_, risk) = run_full_analysis(&db, provider, &id).await.unwrap();
        assert_eq!((risk.overall_score, risk.risk_level.as_str(), risk.unconfirmed_clauses), (67, "high", Some(1)));
        let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
        assert!(flags.len() == 1 && flags[0].description.ends_with(risk_rules::UNCONFIRMED_NOTE), "{flags:?}");
        assert!(risk.left_out_flags.is_none());
    }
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

#[tokio::test]
async fn the_screen_gets_ranges_into_the_very_text_it_is_given_with_and_without_pages() {
    let db = Database::in_memory().unwrap();
    let lines = vec![vec!["Page one says nothing of rent.".to_string()], vec!["Rent is due on the first day.".to_string()]];
    let id = ingest(&db, "screen", &lines, "lease");
    let provider = scripted(vec![clause("rent_and_payment", "is due on the first day."), clause("governing_law", FAKE_LAW), clause("other", "Net 30")]);
    let ext = run_extraction(&db, provider, &id).await.unwrap();

    let seen = clause_checks(&db, &ext.id).await.unwrap();
    let span = &seen.checks[0].spans[0];
    assert_eq!((seen.pages.len(), span.page), (2, 2));
    assert_eq!(&seen.pages[1].text[span.start..span.end], "is due on the first day");
    assert_eq!(seen.checks.iter().map(|c| c.state).collect::<Vec<_>>(), vec!["found", "missing", "too_short"]);
    assert_eq!(seen.checks[0].before.as_deref(), Some("Page one says nothing of rent. Rent"));

    // A document whose pages are not stored and whose PDF is gone: the text without page numbers.
    {
        let conn = db.conn.lock().unwrap();
        conn.execute("DELETE FROM document_pages", []).unwrap();
        conn.execute("UPDATE documents SET stored_path = ''", []).unwrap();
    }
    let seen = clause_checks(&db, &ext.id).await.unwrap();
    let span = &seen.checks[0].spans[0];
    assert_eq!((seen.pages[0].page_number, span.page), (0, 0));
    assert_eq!(&seen.pages[0].text[span.start..span.end], "is due on the first day");
}
