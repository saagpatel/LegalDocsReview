//! Comparison, end to end: real PDFs, the exact diff, no model, then explanations.

use std::sync::Mutex;

use async_trait::async_trait;

use super::compare::*;
use crate::ai::{
    AiProvider, ContractType, ExtractionResponse, OllamaProvider, RiskAssessmentResponse,
};
use crate::db::{comparisons, Database};
use crate::error::{AppError, AppResult};
use crate::testsupport::edits::{fifty, paginate, wrap_paragraphs};

fn two_documents(db: &Database) -> (String, String, crate::testsupport::edits::FiftyEdits) {
    let case = fifty();
    // The copy is reflowed to another width and page length, with another header and footer.
    let a = paginate(&wrap_paragraphs(&case.paragraphs_a, 70), 40, "Example Lease (first draft)");
    let b = paginate(&wrap_paragraphs(&case.paragraphs_b, 52), 33, "Example Lease (second draft) - confidential");
    let id_a = crate::testsupport::ingest(db, "cmp-a", &a, "lease");
    let id_b = crate::testsupport::ingest(db, "cmp-b", &b, "lease");
    (id_a, id_b, case)
}

fn assert_all_fifty_in_order(changes: &[ChangeOut], case: &crate::testsupport::edits::FiftyEdits) {
    assert_eq!(changes.len(), 50, "{}", changes.iter().map(|c| format!("{} | {}", c.text_a, c.text_b)).collect::<Vec<_>>().join("\n"));
    let mut last = 0;
    for e in &case.edits {
        let at = changes
            .iter()
            .position(|c| {
                let para = if e.kind == "delete" { &c.passage_a } else { &c.passage_b };
                para.starts_with(&e.heading)
                    && e.old_words.as_ref().is_none_or(|w| c.text_a.contains(w.as_str()))
                    && e.new_words.as_ref().is_none_or(|w| c.text_b.contains(w.as_str()))
            })
            .unwrap_or_else(|| panic!("edit {} ({}) is missing", e.index, e.kind));
        assert!(at >= last, "edit {} is out of order", e.index);
        last = at;
    }
    for c in changes {
        for t in [&c.text_a, &c.text_b] {
            assert!(!t.contains("draft") && !t.contains("Page "), "a header or page number leaked into a change: {t}");
        }
    }
}

#[test]
fn fifty_planted_edits_in_real_pdfs_all_appear_in_order_with_no_provider_at_all() {
    let db = Database::in_memory().unwrap();
    let (a, b, case) = two_documents(&db);
    let (changes, _) = exact_changes(&db, &a, &b).unwrap();
    assert_all_fifty_in_order(&changes, &case);
    // Page numbers are carried, so each change can be located.
    assert!(changes.iter().all(|c| c.page_a.is_some() && c.page_b.is_some()));
}

#[tokio::test]
async fn with_the_network_off_the_comparison_still_returns_every_change() {
    let db = Database::in_memory().unwrap();
    let (a, b, case) = two_documents(&db);
    // A provider whose address refuses connections, as when Ollama is not running.
    let dead: std::sync::Arc<dyn AiProvider> = std::sync::Arc::new(OllamaProvider::new("http://127.0.0.1:9".into(), "llama3".into()));
    for provider in [None, Some(dead)] {
        let cmp = compare(&db, &a, &b, provider).await.unwrap();
        let changes: Vec<serde_json::Value> = serde_json::from_str(&cmp.differences).unwrap();
        assert_eq!(changes.len(), 50);
        assert!(changes.iter().all(|c| c["explanation"].is_null()));
        assert!(cmp.ai_provider.is_none());
        assert!(cmp.summary.unwrap().starts_with("50 changes found"));
    }
    let conn = db.conn.lock().unwrap();
    let stored: i64 = conn
        .query_row("SELECT COUNT(*) FROM comparisons WHERE document_a_id = ?1", [&a], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, 2);
    let _ = (case, comparisons::Comparison::clone);
}

#[test]
fn identical_documents_say_there_are_no_differences_in_the_words() {
    let db = Database::in_memory().unwrap();
    let case = fifty();
    let lines = paginate(&wrap_paragraphs(&case.paragraphs_a, 70), 40, "Example Lease");
    let a = crate::testsupport::ingest(&db, "same-a", &lines, "lease");
    let reflowed = paginate(&wrap_paragraphs(&case.paragraphs_a, 45), 30, "Example Lease");
    let b = crate::testsupport::ingest(&db, "same-b", &reflowed, "lease");
    let (changes, _) = exact_changes(&db, &a, &b).unwrap();
    assert!(changes.is_empty(), "reflowing alone must show nothing: {} changes", changes.len());
}

struct Explainer {
    fail_after: usize,
    calls: Mutex<usize>,
    seen: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl AiProvider for Explainer {
    fn name(&self) -> &str {
        "explainer"
    }
    async fn extract_clauses(&self, _t: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
        unreachable!("comparison must not extract")
    }
    async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> {
        unreachable!()
    }
    async fn compare_documents(&self, _a: &str, _b: &str, _c: &ContractType) -> AppResult<crate::ai::ComparisonResponse> {
        unreachable!("the model is never asked what changed")
    }
    async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> {
        unreachable!()
    }
    async fn explain_change(&self, pa: &str, pb: &str, _ca: &str, _cb: &str, _c: &ContractType) -> AppResult<String> {
        let mut n = self.calls.lock().unwrap();
        *n += 1;
        self.seen.lock().unwrap().push((pa.to_string(), pb.to_string()));
        if *n > self.fail_after {
            return Err(AppError::AiProvider("gone".into()));
        }
        Ok(format!("Explanation {n}"))
    }
}

#[tokio::test]
async fn the_model_explains_one_change_at_a_time_and_failure_costs_only_the_rest() {
    let db = Database::in_memory().unwrap();
    let (a, b, _case) = two_documents(&db);
    let p = std::sync::Arc::new(Explainer { fail_after: 3, calls: Mutex::new(0), seen: Mutex::new(vec![]) });
    let cmp = compare(&db, &a, &b, Some(p.clone())).await.unwrap();
    let changes: Vec<serde_json::Value> = serde_json::from_str(&cmp.differences).unwrap();
    assert_eq!(changes.len(), 50, "explaining never changes what is listed");
    let explained = changes.iter().filter(|c| !c["explanation"].is_null()).count();
    assert_eq!(explained, 3);
    assert_eq!(changes[0]["explanation"], "Explanation 1");
    assert_eq!(cmp.ai_provider.as_deref(), Some("explainer"));
    // After the first failure it stops asking: 3 good calls and 1 failed one.
    assert_eq!(*p.calls.lock().unwrap(), 4);
    // Each call got one paragraph from each side, not the whole contract.
    let seen = p.seen.lock().unwrap();
    assert!(seen.iter().all(|(pa, pb)| pa.len() < 600 && pb.len() < 600));
}

#[tokio::test]
async fn at_most_forty_changes_are_explained() {
    let db = Database::in_memory().unwrap();
    let (a, b, _case) = two_documents(&db);
    let p = std::sync::Arc::new(Explainer { fail_after: 1000, calls: Mutex::new(0), seen: Mutex::new(vec![]) });
    compare(&db, &a, &b, Some(p.clone())).await.unwrap();
    assert_eq!(*p.calls.lock().unwrap(), 40);
}
