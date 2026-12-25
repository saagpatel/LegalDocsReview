//! The context guard, against a mock Ollama server that refuses what does not fit.

use serde_json::json;

use super::{AiProvider, ContractType, ExtractedClause, ExtractionResponse, OllamaProvider};
use crate::testsupport::mock_ollama::{Handler, MockOllama};
use std::sync::Arc;

fn reply() -> Handler {
    Arc::new(|_| json!({"parties": [], "clauses": []}).to_string())
}

fn extraction_with(text: String) -> ExtractionResponse {
    ExtractionResponse {
        parties: vec![],
        effective_date: None,
        termination_date: None,
        clauses: vec![ExtractedClause {
            clause_type: "rent_and_payment".into(),
            title: "Rent".into(),
            text,
            section_reference: None,
            importance: "high".into(),
        }],
        contract_type: "lease".into(),
        raw_json: String::new(),
        coverage: None,
        unconfirmed_types: vec![],
    }
}

#[tokio::test]
async fn every_request_sets_num_ctx_and_turns_truncate_and_shift_off() {
    let server = MockOllama::start(Some(32768), reply());
    let p = OllamaProvider::new(server.url.clone(), "llama3".into());
    p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap();
    let req = &server.generate_requests()[0];
    assert_eq!(req["truncate"], json!(false));
    assert_eq!(req["shift"], json!(false));
    let ctx = req["options"]["num_ctx"].as_u64().unwrap();
    assert!(ctx > 4096 && ctx < 32768, "num_ctx should follow the need, not the limit: {ctx}");
}

#[tokio::test]
async fn the_text_budget_comes_from_the_models_own_limit() {
    let small = MockOllama::start(Some(8192), reply());
    let big = MockOllama::start(Some(131072), reply());
    let a = OllamaProvider::new(small.url.clone(), "m".into());
    let b = OllamaProvider::new(big.url.clone(), "m".into());
    let (x, y) = (
        a.text_budget_bytes(&ContractType::Lease).await.unwrap().unwrap(),
        b.text_budget_bytes(&ContractType::Lease).await.unwrap().unwrap(),
    );
    assert!(x > 0 && y > x * 10, "{x} {y}");
    // A model that reports nothing gets the conservative 8192 default.
    let none = MockOllama::start(None, reply());
    let c = OllamaProvider::new(none.url.clone(), "m".into());
    assert_eq!(c.text_budget_bytes(&ContractType::Lease).await.unwrap().unwrap(), x);
}

#[tokio::test]
async fn a_limit_that_could_not_be_read_is_asked_for_again_not_remembered() {
    let none = MockOllama::start(None, reply());
    let p = OllamaProvider::new(none.url.clone(), "m".into());
    p.text_budget_bytes(&ContractType::Lease).await.unwrap();
    p.text_budget_bytes(&ContractType::Lease).await.unwrap();
    let shows = none.requests.lock().unwrap().iter().filter(|(path, _)| path == "/api/show").count();
    assert_eq!(shows, 2);
    // A limit that was read is remembered: one request serves both calls.
    let known = MockOllama::start(Some(8192), reply());
    let q = OllamaProvider::new(known.url.clone(), "m".into());
    q.text_budget_bytes(&ContractType::Lease).await.unwrap();
    q.text_budget_bytes(&ContractType::Lease).await.unwrap();
    assert_eq!(known.requests.lock().unwrap().iter().filter(|(path, _)| path == "/api/show").count(), 1);
}

#[tokio::test]
async fn an_oversize_call_is_refused_before_it_is_sent_on_every_path() {
    let server = MockOllama::start(Some(8192), reply());
    let p = OllamaProvider::new(server.url.clone(), "llama3".into());
    let big = "clause text ".repeat(4000);
    let err = p.score_risk(&extraction_with(big.clone()), &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("too long for the model"), "{err}");
    let err = p.extract_clauses(&big, &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("too long for the model"), "{err}");
    assert!(server.generate_requests().is_empty(), "nothing oversize may be sent");
}

#[test]
fn counts_that_disagree_with_the_estimate_fail_only_when_the_reply_was_cut() {
    use super::ollama::check_counts;
    assert!(check_counts(Some(900), 1000, Some("stop")).is_ok());
    assert!(check_counts(Some(1500), 1000, Some("stop")).is_ok());
    assert!(check_counts(Some(1500), 1000, Some("length")).is_err());
    assert!(check_counts(None, 1000, Some("length")).is_ok());
}
