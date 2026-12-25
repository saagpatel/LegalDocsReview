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
async fn a_limit_that_could_not_be_read_is_asked_for_again_not_remembered() {
    let none = MockOllama::start(None, reply());
    let p = OllamaProvider::new(none.url.clone(), "m".into());
    p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap();
    p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap();
    let shows = none.requests.lock().unwrap().iter().filter(|(path, _)| path == "/api/show").count();
    assert_eq!(shows, 2);
    // A limit that was read is remembered: one request serves both calls.
    let known = MockOllama::start(Some(8192), reply());
    let q = OllamaProvider::new(known.url.clone(), "m".into());
    q.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap();
    q.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap();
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
fn a_prompt_that_the_model_counts_as_not_fitting_is_an_error_even_when_it_ended_normally() {
    use super::ollama::check_counts;
    assert!(check_counts(Some(3000), 7096, 4096).is_ok());
    assert!(check_counts(None, 7096, 4096).is_err(), "no count and no known version cannot be checked");
    // An Ollama that cut the prompt reports about num_ctx tokens: prompt plus reply no longer fit.
    assert!(check_counts(Some(7096), 7096, 4096).is_err());
    assert!(check_counts(Some(3001), 7096, 4096).is_err());
}

#[test]
fn versions_are_read_as_numbers() {
    use super::ollama::parse_version;
    assert_eq!(parse_version("0.12.6"), Some((0, 12, 6)));
    assert_eq!(parse_version("v0.13.0-rc1"), Some((0, 13, 0)));
    assert_eq!(parse_version("0.9"), Some((0, 9, 0)));
    assert_eq!(parse_version("dev"), None);
    assert!(parse_version("0.12.5").unwrap() < (0, 12, 6));
}

#[tokio::test]
async fn an_ollama_older_than_0_12_6_is_not_used_and_says_so() {
    let old = MockOllama::start_with_version(Some(8192), "0.12.5", reply());
    let p = OllamaProvider::new(old.url.clone(), "m".into());
    let err = p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("0.12.5") && err.to_string().contains("update Ollama"), "{err}");
    assert!(old.generate_requests().is_empty());
    let new = MockOllama::start_with_version(Some(8192), "0.12.6", reply());
    let q = OllamaProvider::new(new.url.clone(), "m".into());
    assert!(q.extract_clauses("A short lease.", &ContractType::Lease).await.is_ok());
}

#[tokio::test]
async fn an_unknown_limit_does_not_refuse_a_contract_and_is_not_called_the_models_size() {
    // /api/show says nothing: the call is sent, not refused as "the model holds 8192".
    let none = MockOllama::start(None, reply());
    let p = OllamaProvider::new(none.url.clone(), "m".into());
    let text = "word ".repeat(7000); // about 35 KB: more than 8192 tokens' worth at 3 bytes a token
    let r = p.extract_clauses(&text, &ContractType::Lease).await;
    assert!(r.is_ok(), "{r:?}");
    let ctx = none.generate_requests()[0]["options"]["num_ctx"].as_u64().unwrap();
    assert!(ctx > 8192, "num_ctx should follow the need when the limit is unknown: {ctx}");
}

#[tokio::test]
async fn a_model_with_a_tiny_context_is_told_so_not_that_the_text_is_long() {
    let tiny = MockOllama::start(Some(4096), reply());
    let p = OllamaProvider::new(tiny.url.clone(), "m".into());
    let err = p.extract_clauses("Short.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("too small"), "{err}");
    assert!(tiny.generate_requests().is_empty());
}

#[tokio::test]
async fn a_reply_cut_at_the_length_limit_is_an_error() {
    // The mock reports done_reason "length" for a reply that starts with CUT:.
    let cut = MockOllama::start(Some(32768), Arc::new(|_| "CUT:partial".to_string()));
    let p = OllamaProvider::new(cut.url.clone(), "m".into());
    let err = p.generate_summary(&extraction_with("x".into()), &crate::ai::RiskAssessmentResponse {
        overall_score: 1, risk_level: "low".into(), flags: vec![], summary: String::new(),
    }).await.unwrap_err();
    assert!(err.to_string().contains("length limit"), "{err}");
}

#[tokio::test]
async fn text_with_more_tokens_than_the_estimate_is_not_refused_after_a_good_answer() {
    // A text of digits: the mock counts 1.5 times its 4 bytes a token, which is 1.125 times the
    // app's estimate of 3 bytes a token. The headroom of a quarter covers that.
    let text = "1234567890 ".repeat(2700); // about 30 KB
    let known = MockOllama::start_full(Some(131072), "0.13.0", 1.5, reply());
    let p = OllamaProvider::new(known.url.clone(), "m".into());
    let r = p.extract_clauses(&text, &ContractType::Lease).await;
    assert!(r.is_ok(), "a valid contract must not fail after the model answered: {r:?}");
    assert_eq!(known.generate_requests().len(), 1);
    // Where the version is unknown, the model's own count is still checked afterwards. With a known
    // limit that uses the one retry at the limit; with no known limit it is an error.
    let unknown = MockOllama::start_full(Some(131072), "0.0.0", 2.0, reply());
    let q = OllamaProvider::new(unknown.url.clone(), "m".into());
    assert!(q.extract_clauses(&text, &ContractType::Lease).await.is_ok());
    assert_eq!(unknown.generate_requests().len(), 2);
    let nolimit = MockOllama::start_full(None, "0.0.0", 2.0, reply());
    let r = OllamaProvider::new(nolimit.url.clone(), "m".into());
    let err = r.extract_clauses(&text, &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("do not fit"), "{err}");
    assert_eq!(nolimit.generate_requests().len(), 1);
}

#[tokio::test]
async fn a_400_below_the_models_limit_is_retried_once_at_the_limit() {
    // 200 KB at 1.8 x bytes / 4 tokens is more than the headroom gives, but far below 131072.
    let text = "1234567890 ".repeat(18_200);
    let server = MockOllama::start_full(Some(131072), "0.13.0", 1.8, reply());
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    let r = p.extract_clauses(&text, &ContractType::Lease).await;
    assert!(r.is_ok(), "{r:?}");
    let reqs = server.generate_requests();
    assert_eq!(reqs.len(), 2, "one try and exactly one retry");
    assert!(reqs[0]["options"]["num_ctx"].as_u64().unwrap() < 131072);
    assert_eq!(reqs[1]["options"]["num_ctx"].as_u64().unwrap(), 131072);
}

#[tokio::test]
async fn a_400_at_the_limit_is_an_error_after_exactly_one_retry() {
    let server = MockOllama::start_full(Some(131072), "0.13.0", 400.0, reply());
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    let err = p.extract_clauses(&"word ".repeat(400), &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("400"), "{err}");
    assert!(err.to_string().contains("The first try had failed too"), "both reasons are named: {err}");
    assert_eq!(server.generate_requests().len(), 2);
}

#[tokio::test]
async fn a_400_that_is_not_about_the_context_is_not_repeated() {
    let server = MockOllama::start_full(Some(131072), "0.13.0", -1.0, reply());
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    let err = p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("busy"), "{err}");
    assert_eq!(server.generate_requests().len(), 1);
}

#[tokio::test]
async fn a_reply_that_ran_out_of_context_room_is_retried_once_at_the_limit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let handler: Handler = Arc::new(move |p: &str| {
        let first = c.fetch_add(1, Ordering::SeqCst) == 0;
        if first { "CUT:part".to_string() } else { reply()(p) }
    });
    // 30 KB counted at 2 x bytes / 4 tokens: prompt plus the reply allowance is above num_ctx,
    // but the prompt itself still fits, so Ollama answers and ends the reply at "length".
    let text = "1234567890 ".repeat(2700);
    let server = MockOllama::start_full(Some(131072), "0.13.0", 2.0, handler);
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    assert!(p.extract_clauses(&text, &ContractType::Lease).await.is_ok());
    let reqs = server.generate_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1]["options"]["num_ctx"].as_u64().unwrap(), 131072);
}

#[tokio::test]
async fn a_reply_cut_with_room_to_spare_is_sent_exactly_once() {
    let cut = MockOllama::start(Some(131072), Arc::new(|_| "CUT:partial".to_string()));
    let p = OllamaProvider::new(cut.url.clone(), "m".into());
    let err = p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("length limit"), "{err}");
    assert_eq!(cut.generate_requests().len(), 1, "a second try would stop at the same place");
}

#[tokio::test]
async fn a_server_that_answers_neither_version_nor_model_is_refused_plainly() {
    let server = MockOllama::start_with_version(None, "none", reply());
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    let err = p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("did not answer"), "{err}");
    assert!(server.generate_requests().is_empty());
}

#[tokio::test]
async fn an_unknown_version_with_no_prompt_count_cannot_be_checked() {
    let server = MockOllama::start_full(Some(8192), "0.0.0", 0.0, reply());
    let p = OllamaProvider::new(server.url.clone(), "m".into());
    let err = p.extract_clauses("A short lease.", &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("did not say how many prompt tokens"), "{err}");
}

#[tokio::test]
async fn a_source_build_reporting_0_0_0_is_not_refused_as_too_old() {
    let src = MockOllama::start_with_version(Some(8192), "0.0.0", reply());
    let p = OllamaProvider::new(src.url.clone(), "m".into());
    assert!(p.extract_clauses("A short lease.", &ContractType::Lease).await.is_ok());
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

