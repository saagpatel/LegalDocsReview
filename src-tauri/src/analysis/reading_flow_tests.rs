//! The reading path end to end against a mock Ollama: guard, windows, coverage, no missing flags.

use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::ai::{AiProvider, Coverage, ExtractionResponse, OllamaProvider};
use crate::db::Database;
use crate::testsupport::contracts::*;
use crate::testsupport::mock_ollama::{Handler, MockOllama};

const PLANTS: &[(&str, &str)] = &[
    (PLANT_FIRST, "security_deposit"),
    (PLANT_MIDDLE, "use_restrictions"),
    (PLANT_LAST, "governing_law"),
];

/// Extraction replies quote whichever planted sentences are in the prompt. Risk replies always
/// claim a missing indemnification clause, to see what the app does with it.
fn handler() -> Handler {
    Arc::new(|prompt: &str| {
        if prompt.contains("DOCUMENT TEXT:") {
            let clauses: Vec<Value> = PLANTS
                .iter()
                .filter(|(s, _)| prompt.contains(s))
                .map(|(s, t)| json!({"clause_type": t, "title": t, "text": s, "section_reference": null, "importance": "high"}))
                .collect();
            json!({"parties": ["Harbor Holdings", "Beacon Works"], "clauses": clauses, "contract_type": "lease"}).to_string()
        } else if prompt.contains("EXTRACTED CLAUSES") && prompt.contains("risk assessment") {
            json!({"overall_score": 20, "risk_level": "low", "summary": "Fine.", "flags": [
                {"category": "indemnification", "severity": "high", "description": "No indemnification clause found.", "clause_reference": null, "suggestion": null},
                {"category": "payment", "severity": "low", "description": "Late fees are 5 percent.", "clause_reference": null, "suggestion": null}
            ]}).to_string()
        } else {
            "A short summary.".to_string()
        }
    })
}

fn forty_pages() -> Vec<Vec<String>> {
    lease_lines(40, &[(0, PLANT_FIRST), (19, PLANT_MIDDLE), (39, PLANT_LAST)])
}

fn provider(url: &str) -> Arc<dyn AiProvider> {
    Arc::new(OllamaProvider::new(url.to_string(), "llama3".to_string()))
}

fn stored_extraction(db: &Database, id: &str) -> ExtractionResponse {
    let conn = db.conn.lock().unwrap();
    let ext = extractions::list_by_document(&conn, id).unwrap();
    serde_json::from_str(&ext[0].extracted_data).unwrap()
}

fn has(ext: &ExtractionResponse, sentence: &str) -> bool {
    ext.clauses.iter().any(|c| c.text == sentence)
}

fn guard_held(server: &MockOllama, limit: usize) {
    for req in server.generate_requests() {
        assert_eq!(req["truncate"], json!(false));
        assert_eq!(req["shift"], json!(false));
        let ctx = req["options"]["num_ctx"].as_u64().unwrap() as usize;
        assert!(ctx <= limit, "num_ctx {ctx} above the model's limit {limit}");
    }
}

#[tokio::test]
async fn small_model_reads_what_fits_and_says_so_without_flagging_anything_missing() {
    let server = MockOllama::start(Some(8192), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "small", &forty_pages(), "lease");

    let (_, risk) = run_full_analysis(&db, provider(&server.url), &id).await.unwrap();

    let ext = stored_extraction(&db, &id);
    let cov: Coverage = ext.coverage.clone().unwrap();
    guard_held(&server, 8192);
    assert_eq!(cov.page_count, 40);
    assert!(cov.windows_total <= 12);
    // Either everything came back, or the line says part and nothing is flagged missing.
    if cov.complete {
        assert!(has(&ext, PLANT_FIRST) && has(&ext, PLANT_MIDDLE) && has(&ext, PLANT_LAST));
    } else {
        assert!(cov.line().starts_with("Read pages 1-"), "{}", cov.line());
        assert!(cov.line().ends_with(" of 40"));
        assert!(has(&ext, PLANT_FIRST), "page 1 is always in the first window");
        assert!(!cov.read_pages.contains(&40));
        assert!(!has(&ext, PLANT_LAST));
        let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
        assert!(flags.iter().all(|f| !risk_rules::claims_missing(&f.description)), "{flags:?}");
        assert!(flags.iter().any(|f| f.description.contains("Late fees")), "ordinary flags stay");
        assert_eq!(flags.len(), 1, "no rule flags on a part reading: {flags:?}");
    }
    // The parts that were read are covered by the pages the clauses came from.
    if has(&ext, PLANT_MIDDLE) {
        assert!(cov.read_pages.contains(&20));
    }
}

#[tokio::test]
async fn windows_forced_to_one_say_read_part_and_flag_nothing() {
    let server = MockOllama::start(Some(8192), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "one", &forty_pages(), "lease");

    let p = provider(&server.url);
    let ext_rec = run_extraction_with(&db, p.clone(), &id, 1).await.unwrap();
    let risk = run_risk_assessment(&db, p, &id, &ext_rec.id).await.unwrap();

    let ext = stored_extraction(&db, &id);
    let cov = ext.coverage.clone().unwrap();
    assert_eq!(cov.windows_total, 1);
    assert!(!cov.complete);
    assert!(cov.line().starts_with("Read pages 1-"));
    assert!(has(&ext, PLANT_FIRST) && !has(&ext, PLANT_MIDDLE) && !has(&ext, PLANT_LAST));
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.iter().all(|f| !risk_rules::claims_missing(&f.description)));
    assert!(!flags.iter().any(|f| f.category == "governing_law" && f.description.contains("No governing law")));
    assert_eq!(server.generate_requests().iter().filter(|r| r["prompt"].as_str().unwrap().contains("DOCUMENT TEXT:")).count(), 1);
}

#[tokio::test]
async fn a_longer_reading_model_gets_all_three_in_two_windows() {
    let server = MockOllama::start(Some(131072), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "long", &forty_pages(), "lease");

    run_full_analysis(&db, provider(&server.url), &id).await.unwrap();

    let ext = stored_extraction(&db, &id);
    let cov = ext.coverage.clone().unwrap();
    guard_held(&server, 131072);
    assert!(cov.complete);
    assert_eq!(cov.line(), "Read all 40 pages");
    assert!(has(&ext, PLANT_FIRST) && has(&ext, PLANT_MIDDLE) && has(&ext, PLANT_LAST));
    // A full reading may flag what is missing: the lease has no maintenance clause.
    let conn = db.conn.lock().unwrap();
    let risks = risk_assessments::get_by_document(&conn, &id).unwrap();
    let flags: Vec<RiskFlag> = serde_json::from_str(&risks[0].flags).unwrap();
    assert!(flags.iter().any(|f| f.description.contains("No maintenance and repairs clause")), "{flags:?}");
}

#[tokio::test]
async fn num_ctx_follows_the_estimate_not_the_limit() {
    let server = MockOllama::start(Some(131072), handler());
    let db = Database::in_memory().unwrap();
    let lines = lease_lines(2, &[(0, PLANT_FIRST)]);
    let id = crate::testsupport::ingest(&db, "ctx", &lines, "lease");
    run_extraction(&db, provider(&server.url), &id).await.unwrap();
    let reqs = server.generate_requests();
    let ctx = reqs[0]["options"]["num_ctx"].as_u64().unwrap();
    assert!(ctx < 20000, "a two page contract should not ask for {ctx} tokens");
    assert!(ctx > 4096);
}

#[tokio::test]
async fn a_page_too_big_for_the_model_is_never_sent_and_stays_unread() {
    let server = MockOllama::start(Some(8192), handler());
    let db = Database::in_memory().unwrap();
    let mut lines = lease_lines(3, &[(0, PLANT_FIRST), (2, PLANT_LAST)]);
    // Page 2 is a wall of text no 8k model can take next to its reply.
    lines[1] = (0..400).map(|i| format!("Wall line {i} {}", "word ".repeat(18))).collect();
    let id = crate::testsupport::ingest(&db, "wall", &lines, "lease");

    run_extraction(&db, provider(&server.url), &id).await.unwrap();

    let cov = stored_extraction(&db, &id).coverage.unwrap();
    assert!(!cov.complete);
    assert!(!cov.read_pages.contains(&2), "{:?}", cov.read_pages);
    for req in server.generate_requests() {
        assert!(!req["prompt"].as_str().unwrap().contains("Wall line 10 "), "the oversize page was sent");
    }
}

#[tokio::test]
async fn invalid_json_in_one_window_leaves_those_pages_unread() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c2 = calls.clone();
    let inner = handler();
    let h: Handler = Arc::new(move |prompt: &str| {
        if prompt.contains("DOCUMENT TEXT:") && c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            return "this is not json".to_string();
        }
        inner(prompt)
    });
    let server = MockOllama::start(Some(8192), h);
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "badjson", &forty_pages(), "lease");

    run_extraction(&db, provider(&server.url), &id).await.unwrap();

    let cov = stored_extraction(&db, &id).coverage.unwrap();
    assert!(!cov.complete);
    assert_eq!(cov.windows_ok, cov.windows_total - 1);
    // Windows are (1-3), (3-5), (5-7)...: the failed second window leaves page 4 unread,
    // because the only other window that holds it is the one that failed.
    assert!(cov.read_pages.contains(&3) && cov.read_pages.contains(&5));
    assert!(!cov.read_pages.contains(&4), "{:?}", cov.read_pages);
}

#[tokio::test]
async fn every_window_failing_is_an_error_not_an_empty_result() {
    let h: Handler = Arc::new(|_| "nope".to_string());
    let server = MockOllama::start(Some(8192), h);
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "allbad", &lease_lines(2, &[]), "lease");
    assert!(run_extraction(&db, provider(&server.url), &id).await.is_err());
    let conn = db.conn.lock().unwrap();
    assert_eq!(documents::get_by_id(&conn, &id).unwrap().processing_status, "error");
}

#[tokio::test]
async fn the_risk_call_has_the_same_guard() {
    let server = MockOllama::start(Some(8192), handler());
    let p = OllamaProvider::new(server.url.clone(), "llama3".into());
    let big = "clause text ".repeat(4000);
    let ext = ExtractionResponse {
        parties: vec![],
        effective_date: None,
        termination_date: None,
        clauses: vec![crate::ai::ExtractedClause {
            clause_type: "rent_and_payment".into(),
            title: "Rent".into(),
            text: big,
            section_reference: None,
            importance: "high".into(),
        }],
        contract_type: "lease".into(),
        raw_json: String::new(),
        coverage: None,
        unconfirmed_types: vec![],
        skipped: vec![],
    };
    let err = p.score_risk(&ext, &ContractType::Lease).await.unwrap_err();
    assert!(err.to_string().contains("too long for the model"), "{err}");
    assert!(server.generate_requests().is_empty(), "an oversize risk prompt must not be sent");
}

#[tokio::test]
async fn an_old_result_without_coverage_never_flags_missing_clauses() {
    let server = MockOllama::start(Some(8192), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "old", &lease_lines(2, &[]), "lease");
    // A result stored before coverage was recorded.
    let old = r#"{"parties":[],"effective_date":null,"termination_date":null,"clauses":[],"contract_type":"lease","raw_json":"{}"}"#;
    let ext_id = {
        let conn = db.conn.lock().unwrap();
        extractions::insert(&conn, &extractions::CreateExtraction {
            document_id: id.clone(),
            ai_provider: "ollama".into(),
            ai_model: None,
            contract_type: "lease".into(),
            extracted_data: old.into(),
            confidence_score: None,
            processing_time_ms: None,
        }).unwrap().id
    };
    let risk = run_risk_assessment(&db, provider(&server.url), &id, &ext_id).await.unwrap();
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.iter().all(|f| !risk_rules::claims_missing(&f.description)), "{flags:?}");
}

#[test]
fn coverage_lines() {
    let c = |read: &[i32], total: i32, complete: bool| Coverage {
        page_count: total,
        read_pages: read.to_vec(),
        windows_total: 1,
        windows_ok: 1,
        paged: true,
        complete,
        empty_pages: vec![],
    };
    assert_eq!(c(&[1, 2, 3], 3, true).line(), "Read all 3 pages");
    assert_eq!(c(&[1], 1, true).line(), "Read all 1 page");
    assert_eq!(c(&[1, 2, 3, 5, 7, 8], 12, false).line(), "Read pages 1-3, 5, 7-8 of 12");
    let unpaged = Coverage { paged: false, page_count: 0, ..c(&[], 0, true) };
    assert_eq!(unpaged.line(), "Read the whole text");
}

fn blank_page_case(blank_at: usize) -> Vec<Vec<String>> {
    let mut lines = lease_lines(6, &[(0, PLANT_FIRST)]);
    lines[blank_at] = vec![];
    lines
}

#[tokio::test]
async fn a_blank_page_in_the_middle_is_not_read_and_nothing_is_flagged_missing() {
    let server = MockOllama::start(Some(131072), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "blank-mid", &blank_page_case(3), "lease");
    let (_, risk) = run_full_analysis(&db, provider(&server.url), &id).await.unwrap();
    let cov = stored_extraction(&db, &id).coverage.unwrap();
    assert!(!cov.complete);
    assert_eq!(cov.empty_pages, vec![4]);
    assert_eq!(cov.line(), "Read pages 1-3, 5-6 of 6. Page 4 has no text; it may be a scan.");
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    assert!(flags.iter().all(|f| !risk_rules::claims_missing(&f.description)), "{flags:?}");
    for req in server.generate_requests() {
        assert!(!req["prompt"].as_str().unwrap().contains("[Page 4]"));
    }
}

#[tokio::test]
async fn a_blank_last_page_is_not_read_either() {
    let server = MockOllama::start(Some(131072), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "blank-last", &blank_page_case(5), "lease");
    run_full_analysis(&db, provider(&server.url), &id).await.unwrap();
    let cov = stored_extraction(&db, &id).coverage.unwrap();
    assert!(!cov.complete);
    assert_eq!(cov.line(), "Read pages 1-5 of 6. Page 6 has no text; it may be a scan.");
}
