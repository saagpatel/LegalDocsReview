//! Risk scoring when the clauses do not fit one call: split, merge, never call anything missing.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::ai::{ExtractedClause, OllamaProvider, RiskFlag};
use crate::db::Database;
use crate::testsupport::contracts::lease_lines;
use crate::testsupport::mock_ollama::{Handler, MockOllama};

#[tokio::test]
async fn clauses_that_do_not_fit_one_call_are_scored_in_parts_and_merged() {
    let db = Database::in_memory().unwrap();
    let lines = lease_lines(6, &[]);
    let id = crate::testsupport::ingest(&db, "risk-parts", &lines, "lease");
    // Six clauses of a page each: quotes that really are in the contract, about 16 KB in all.
    let clauses: Vec<ExtractedClause> = lines
        .iter()
        .enumerate()
        .map(|(i, page)| ExtractedClause {
            clause_type: ["rent_and_payment", "security_deposit", "lease_term", "use_restrictions", "insurance_requirements", "governing_law"][i].into(),
            title: format!("Clause {i}"),
            text: page[1..].join(" "),
            section_reference: None,
            importance: "medium".into(),
        })
        .collect();
    let stored = serde_json::to_string(&json!({
        "parties": [], "clauses": clauses, "contract_type": "lease", "raw_json": "",
        "coverage": {"page_count": 6, "read_pages": [1,2,3,4,5,6], "windows_total": 1, "windows_ok": 1, "paged": true, "complete": true}
    }))
    .unwrap();
    let ext_id = {
        let conn = db.conn.lock().unwrap();
        extractions::insert(&conn, &extractions::CreateExtraction {
            document_id: id.clone(), ai_provider: "ollama".into(), ai_model: None, contract_type: "lease".into(),
            extracted_data: stored, confidence_score: None, processing_time_ms: None,
        }).unwrap().id
    };

    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = calls.clone();
    let h: Handler = Arc::new(move |prompt: &str| {
        let mut c = seen.lock().unwrap();
        c.push(prompt.to_string());
        let n = c.len();
        let (score, extra) = if n == 1 { (30, "Pets are banned.") } else { (55, "Parking is limited.") };
        json!({"overall_score": score, "risk_level": "low", "summary": format!("Part {n} is fine."), "flags": [
            {"category": "payment", "severity": "low", "description": "Late fees are 5 percent."},
            {"category": "other", "severity": "high", "description": "No indemnification clause found."},
            {"category": "other", "severity": "low", "description": extra}
        ]})
        .to_string()
    });
    let server = MockOllama::start(Some(8192), h);
    let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(server.url.clone(), "llama3".into()));

    let risk = run_risk_assessment(&db, provider, &id, &ext_id).await.unwrap();

    assert!(calls.lock().unwrap().len() >= 2, "the clauses should not fit one call");
    for req in server.generate_requests() {
        assert!(req["options"]["num_ctx"].as_u64().unwrap() <= 8192);
    }
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).unwrap();
    // The repeated flag is counted once, and no part's "missing" claim survives.
    assert_eq!(flags.iter().filter(|f| f.description == "Late fees are 5 percent.").count(), 1, "{flags:?}");
    assert!(flags.iter().any(|f| f.description == "Parking is limited."));
    // (The rule flag about a maintenance clause is a rule on a full reading, not a model claim.)
    assert!(!flags.iter().any(|f| f.description.contains("indemnification")), "{flags:?}");
    assert_eq!(risk.overall_score, 55, "the riskiest part decides");
    assert_eq!(risk.risk_level, "medium");
    assert!(risk.summary.as_deref().unwrap().contains("Part 1") && risk.summary.as_deref().unwrap().contains("Part 2"));
    // Every part was told it saw only some of the clauses.
    for p in calls.lock().unwrap().iter() {
        assert!(p.contains("Do NOT report any clause as missing"), "a part must not claim anything missing");
    }
}

#[test]
fn split_clauses_groups_by_size_and_never_loses_one() {
    let mk = |n: usize| ExtractedClause { clause_type: "x".into(), title: "t".into(), text: "w".repeat(n), section_reference: None, importance: "low".into() };
    let cs = vec![mk(400), mk(400), mk(400), mk(5000), mk(10)];
    let parts = split_clauses(&cs, Some(1000), |c| c.text.len() + 50);
    assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), 5);
    assert!(parts.len() >= 3);
    assert_eq!(split_clauses(&cs, None, |c| c.text.len()).len(), 1);
    assert_eq!(split_clauses(&[], Some(10), |c| c.text.len()).len(), 1);
}

/// Many mid-sized clauses, so part sizes land close to the model's limit. The mock refuses any
/// call that does not fit, so a part that is too big fails the run.
#[tokio::test]
async fn many_clauses_of_uneven_size_all_fit_their_part() {
    let db = Database::in_memory().unwrap();
    let lines = lease_lines(8, &[]);
    let id = crate::testsupport::ingest(&db, "risk-parts-many", &lines, "lease");
    let mut clauses = Vec::new();
    for (p, page) in lines.iter().enumerate() {
        for (k, chunk) in page[1..].chunks(5 + (p + 1) % 4).enumerate() {
            clauses.push(ExtractedClause {
                clause_type: "other".into(),
                title: format!("c{p}-{k}"),
                text: chunk.join(" "),
                section_reference: None,
                importance: "low".into(),
            });
        }
    }
    let total = clauses.len();
    let stored = serde_json::to_string(&json!({
        "parties": [], "clauses": clauses, "contract_type": "lease", "raw_json": "",
        "coverage": {"page_count": 8, "read_pages": [1,2,3,4,5,6,7,8], "windows_total": 1, "windows_ok": 1, "paged": true, "complete": true}
    }))
    .unwrap();
    let ext_id = {
        let conn = db.conn.lock().unwrap();
        extractions::insert(&conn, &extractions::CreateExtraction {
            document_id: id.clone(), ai_provider: "ollama".into(), ai_model: None, contract_type: "lease".into(),
            extracted_data: stored, confidence_score: None, processing_time_ms: None,
        }).unwrap().id
    };
    let h: Handler = Arc::new(|_| json!({"overall_score": 20, "risk_level": "low", "summary": "ok", "flags": []}).to_string());
    let server = MockOllama::start(Some(8192), h);
    let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(server.url.clone(), "llama3".into()));
    run_risk_assessment(&db, provider, &id, &ext_id).await.expect("every part must fit the model");
    let calls = server.generate_requests().len();
    assert!(calls >= 3, "{total} clauses should need several parts, got {calls}");
}
