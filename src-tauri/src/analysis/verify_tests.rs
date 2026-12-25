//! Quotes against the contract, at the level of the finished analysis and the exported report.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::*;
use crate::ai::{
    AiProvider, ComparisonResponse, ExtractedClause, RiskAssessmentResponse, RiskFlag,
};
use crate::analysis::reading::ReadPage;
use crate::analysis::verify::{check_clauses, ClauseCheck};
use crate::db::Database;
use crate::testsupport::synth;

fn mutations(text: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(pos) = text.find(|c: char| c.is_ascii_digit()) {
        let mut s = text.to_string();
        let d = s.as_bytes()[pos];
        let nd = if d == b'9' { b'1' } else { d + 1 };
        s.replace_range(pos..pos + 1, std::str::from_utf8(&[nd]).unwrap());
        out.push(("a changed number", s));
    }
    if text.contains(" shall not ") {
        out.push(("a dropped not", text.replacen(" shall not ", " shall ", 1)));
    } else if text.contains(" shall ") {
        out.push(("shall became may", text.replacen(" shall ", " may ", 1)));
    } else if text.contains(" may ") {
        out.push(("may became must", text.replacen(" may ", " must ", 1)));
    }
    out.push(("an invented sentence", "The Tenant shall keep exactly seven goldfish in the lobby at all times of year.".to_string()));
    out
}

fn page_rows(db: &Database, id: &str) -> Vec<ReadPage> {
    let conn = db.conn.lock().unwrap();
    pages::list(&conn, id)
        .unwrap()
        .into_iter()
        .map(|p| ReadPage { number: p.page_number as u32, text: p.text })
        .collect()
}

/// Ten synthetic contracts, laid out and passed through the real PDF reader. Every true quote
/// (and noisy copies of it) must be found; every planted fake must stay grey.
#[test]
fn ten_contracts_true_quotes_green_and_planted_fakes_grey() {
    let db = Database::in_memory().unwrap();
    let (mut total, mut grey, mut fakes, mut green_fakes) = (0, 0, 0, Vec::new());
    for (ci, c) in synth::ten().iter().enumerate() {
        let lines = synth::layout(c, 46 + ci * 3, 30);
        let id = crate::testsupport::ingest(&db, &format!("ten{ci}"), &lines, c.kind);
        let pages = page_rows(&db, &id);
        assert!(pages.len() >= 2, "contract {ci} should run over a page break");
        for (ty, text) in &c.clauses {
            let noisy = [
                text.clone(),
                text.replace('\'', "\u{2019}"),
                text.trim_end_matches('.').to_string(),
                text.replace(' ', "  "),
            ];
            for q in noisy {
                total += 1;
                let clause = ExtractedClause { clause_type: ty.clone(), title: ty.clone(), text: q.clone(), section_reference: None, importance: "high".into() };
                if !check_clauses(&pages, &[clause])[0].confirmed {
                    grey += 1;
                    eprintln!("grey true quote, contract {ci}, {ty}: {q}");
                }
            }
            for (what, fake) in mutations(text) {
                fakes += 1;
                let clause = ExtractedClause { clause_type: ty.clone(), title: ty.clone(), text: fake.clone(), section_reference: None, importance: "high".into() };
                if check_clauses(&pages, &[clause])[0].confirmed {
                    green_fakes.push(format!("contract {ci} {ty}: {what}"));
                }
            }
        }
    }
    eprintln!("true quotes: {total}, grey: {grey}; planted fakes: {fakes}, wrongly green: {}", green_fakes.len());
    assert!(green_fakes.is_empty(), "{green_fakes:?}");
    assert!(grey * 5 <= total, "more than 20 percent of true quotes stayed grey: {grey} of {total}");
    assert_eq!(grey, 0);
}

/// A provider that returns what the test tells it to, and remembers what it was shown.
struct Scripted {
    clauses: Vec<ExtractedClause>,
    flags: Vec<RiskFlag>,
    risk_clause_count: Mutex<Vec<usize>>,
    risk_unconfirmed: Mutex<Vec<Vec<String>>>,
    summary_clause_count: Mutex<Vec<usize>>,
    budget: Option<usize>,
}

#[async_trait]
impl AiProvider for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    async fn text_budget_bytes(&self, _ct: &ContractType) -> AppResult<Option<usize>> {
        Ok(self.budget)
    }
    async fn extract_clauses(&self, _text: &str, ct: &ContractType) -> AppResult<ExtractionResponse> {
        Ok(ExtractionResponse {
            parties: vec!["Example Landlord".into(), "Example Tenant".into()],
            effective_date: None,
            termination_date: None,
            clauses: self.clauses.clone(),
            contract_type: format!("{ct:?}").to_lowercase(),
            raw_json: String::new(),
            coverage: None,
            unconfirmed_types: vec![],
            skipped: vec![],
        })
    }
    async fn score_risk(&self, e: &ExtractionResponse, _ct: &ContractType) -> AppResult<RiskAssessmentResponse> {
        self.risk_clause_count.lock().unwrap().push(e.clauses.len());
        self.risk_unconfirmed.lock().unwrap().push(e.unconfirmed_types.clone());
        Ok(RiskAssessmentResponse {
            // Each clause the model is shown adds 5 to the score.
            overall_score: 5 * e.clauses.len() as i32,
            risk_level: "low".into(),
            flags: self.flags.clone(),
            summary: "ok".into(),
        })
    }
    async fn compare_documents(&self, _a: &str, _b: &str, _ct: &ContractType) -> AppResult<ComparisonResponse> {
        unreachable!()
    }
    async fn explain_change(&self, _a: &str, _b: &str, _ca: &str, _cb: &str, _c: &ContractType) -> AppResult<String> {
        unreachable!()
    }
    async fn generate_summary(&self, e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> {
        self.summary_clause_count.lock().unwrap().push(e.clauses.len());
        Ok("A short summary.".into())
    }
}

fn flag(category: &str, severity: &str, description: &str) -> RiskFlag {
    RiskFlag { category: category.into(), severity: severity.into(), description: description.into(), clause_reference: None, suggestion: None }
}

fn scripted(clauses: Vec<ExtractedClause>) -> Arc<Scripted> {
    Arc::new(Scripted {
        clauses,
        flags: vec![
            flag("governing_law", "high", "No governing law clause found."),
            flag("insurance", "high", "The insurance requirements clause is missing."),
            flag("payment", "low", "Late fees are charged."),
        ],
        risk_clause_count: Mutex::new(vec![]),
        risk_unconfirmed: Mutex::new(vec![]),
        summary_clause_count: Mutex::new(vec![]),
        budget: None,
    })
}

fn clause(t: &str, text: &str) -> ExtractedClause {
    ExtractedClause { clause_type: t.into(), title: t.replace('_', " "), text: text.into(), section_reference: None, importance: "medium".into() }
}

const FAKE_LAW: &str = "This Lease is governed by the laws of the Kingdom of Atlantis.";
const FAKE_INSURANCE: &str = "The Tenant shall insure the premises against meteor strikes for ten million dollars.";

/// The model returns eight true clauses and two invented ones, for the only governing law and the
/// only insurance clause it claims. Then: the invented ones are grey, they are left out of what the
/// scorer sees and of its score, they raise no missing flag, and the report says so.
#[tokio::test]
async fn fakes_are_grey_unscored_unflagged_and_reported_as_such() {
    let db = Database::in_memory().unwrap();
    let lease = &synth::ten()[0];
    let id = crate::testsupport::ingest(&db, "fakes", &synth::layout(lease, 55, 30), "lease");

    let mut clauses: Vec<ExtractedClause> = lease
        .clauses
        .iter()
        .filter(|(t, _)| t != "governing_law" && t != "insurance_requirements")
        .map(|(t, x)| clause(t, x))
        .collect();
    let true_count = clauses.len();
    clauses.push(clause("governing_law", FAKE_LAW));
    clauses.push(clause("insurance_requirements", FAKE_INSURANCE));
    let provider = scripted(clauses);

    let (ext, risk) = run_full_analysis(&db, provider.clone(), &id).await.unwrap();

    // The scorer saw only the confirmed clauses, and was told which types are unconfirmed.
    assert_eq!(*provider.risk_clause_count.lock().unwrap(), vec![true_count]);
    let mut told = provider.risk_unconfirmed.lock().unwrap()[0].clone();
    told.sort();
    assert_eq!(told, vec!["governing_law", "insurance_requirements"]);
    assert_eq!(risk.overall_score, 5 * true_count as i32, "fakes must not move the score");

    // No missing-clause flag for either invented type: not from the rules, not from the model.
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(!flags.iter().any(|f| f.description.contains("governing law") || f.description.contains("insurance")), "{flags:?}");
    assert!(flags.iter().any(|f| f.description.contains("Late fees")), "other model flags stay");
    assert!(flags.iter().all(|f| f.severity != "high"), "{flags:?}");

    // The summary writer is not shown the invented clauses either.
    // (It runs when the report is made.)
    let stored: ExtractionResponse = serde_json::from_str(&ext.extracted_data).unwrap();
    assert_eq!(stored.clauses.len(), true_count + 2);

    let report = report::compose_report(&db, provider.clone(), &id).await.unwrap();
    assert_eq!(*provider.summary_clause_count.lock().unwrap(), vec![true_count]);
    assert!(report.contains("Read all "), "{report}");
    assert!(report.contains(&format!("Quotes checked against the contract: {} of {} found", true_count, true_count + 2)));
    assert_eq!(report.matches("Status: Not confirmed").count(), 2);
    assert_eq!(report.matches("Status: In the contract").count(), true_count);
    assert!(report.contains("Status: In the contract (page"), "confirmed quotes print their page numbers: {report}");
    assert!(!report.contains("Not found in the contract: governing law"), "{report}");
    assert!(!report.contains("insurance requirements,") && !report.contains("insurance requirements\n\n"), "an unconfirmed type is present, not missing");

    // The checks that the reader and ClauseTable use.
    let pages = page_rows(&db, &id);
    let checks: Vec<ClauseCheck> = check_clauses(&pages, &stored.clauses);
    assert!(checks.iter().take(true_count).all(|c| c.confirmed));
    assert!(checks.iter().skip(true_count).all(|c| !c.confirmed));
}

/// A part reading never says a clause is missing, in the flags or in the report.
#[tokio::test]
async fn a_part_reading_flags_nothing_missing_in_the_analysis_or_the_report() {
    let db = Database::in_memory().unwrap();
    let lease = &synth::ten()[1];
    let id = crate::testsupport::ingest(&db, "part", &synth::layout(lease, 40, 12), "lease");
    // Three of the ten types came back; the rest sat on pages that were not read.
    let clauses: Vec<ExtractedClause> = lease.clauses.iter().take(3).map(|(t, x)| clause(t, x)).collect();
    let provider = Arc::new(Scripted { budget: Some(900), ..Arc::try_unwrap(scripted(clauses)).ok().unwrap() });

    let ext = run_extraction_with(&db, provider.clone(), &id, 1).await.unwrap();
    let risk = run_risk_assessment(&db, provider.clone(), &id, &ext.id).await.unwrap();

    let stored: ExtractionResponse = serde_json::from_str(&ext.extracted_data).unwrap();
    assert!(!stored.coverage.as_ref().unwrap().complete);
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.iter().all(|f| !risk_rules::claims_missing(&f.description)), "{flags:?}");
    assert!(flags.iter().all(|f| f.severity != "high"));

    let report = report::compose_report(&db, provider, &id).await.unwrap();
    assert!(report.contains("Read pages 1"), "{report}");
    assert!(!report.contains("Read all"), "{report}");
    assert!(report.contains("Not read, so nothing is said about:"));
    assert!(!report.contains("Not found in the contract"));
}

/// A full reading does say what is missing, and a result with no coverage never does.
#[tokio::test]
async fn only_a_full_reading_says_not_found() {
    let db = Database::in_memory().unwrap();
    let lease = &synth::ten()[2];
    let id = crate::testsupport::ingest(&db, "full", &synth::layout(lease, 60, 30), "lease");
    let clauses: Vec<ExtractedClause> = lease.clauses.iter().filter(|(t, _)| t != "security_deposit").map(|(t, x)| clause(t, x)).collect();
    let provider = scripted(clauses);
    let (_, risk) = run_full_analysis(&db, provider.clone(), &id).await.unwrap();
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.iter().any(|f| f.description.contains("No security deposit clause")), "{flags:?}");
    let report = report::compose_report(&db, provider, &id).await.unwrap();
    assert!(report.contains("Not found in the contract: security deposit"), "{report}");
}
