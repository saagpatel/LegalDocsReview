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

/// Stands on every page, so that every window has a clause to name.
const EVERYWHERE: &str = "Example Lease Agreement";

/// Extraction replies quote whichever planted sentences are in the prompt. Risk replies always
/// claim a missing indemnification clause, to see what the app does with it.
fn handler() -> Handler {
    Arc::new(|prompt: &str| {
        if prompt.contains("DOCUMENT TEXT:") {
            let clauses: Vec<Value> = PLANTS
                .iter()
                .chain(&[(EVERYWHERE, "other")])
                .filter(|(s, _)| prompt.contains(s))
                .map(|(s, t)| json!({"clause_type": t, "title": t, "text": s, "section_reference": null, "importance": "high"}))
                .collect();
            json!({"parties": ["Harbor Holdings", "Beacon Works"], "clauses": clauses, "contract_type": "lease"}).to_string()
        } else if prompt.contains("EXTRACTED CLAUSES") && prompt.contains("risk assessment") {
            json!({"overall_score": 20, "risk_level": "low", "summary": "Fine.", "flags": [
                {"category": "indemnification", "severity": "high", "about_absence": true, "description": "There is no indemnification clause.", "clause_reference": null, "suggestion": null},
                {"category": "payment", "severity": "low", "about_absence": false, "description": "Late fees are 5 percent.", "clause_reference": null, "suggestion": null}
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
        assert!(flags.iter().all(|f| f.about_absence != Some(true)), "{flags:?}");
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
    assert!(flags.iter().all(|f| f.about_absence != Some(true)));
    assert!(!flags.iter().any(|f| f.category == "governing_law" && f.description.contains("No governing law")));
    assert_eq!(server.generate_requests().iter().filter(|r| r["prompt"].as_str().unwrap().contains("DOCUMENT TEXT:")).count(), 1);
    // The score and the summary are labelled as covering only what was read.
    let summary = risk.summary.clone().unwrap();
    assert!(summary.starts_with(&cov.line()[..10]) && summary.contains("cover only what was read"), "{summary}");
    // The model flag about an absence was dropped by the field, whatever its wording.
    assert!(!flags.iter().any(|f| f.description.contains("indemnification")));
}

#[tokio::test]
async fn a_longer_reading_model_reads_all_forty_pages_in_one_window() {
    let server = MockOllama::start(Some(131072), handler());
    let db = Database::in_memory().unwrap();
    let id = crate::testsupport::ingest(&db, "long", &forty_pages(), "lease");

    run_full_analysis(&db, provider(&server.url), &id).await.unwrap();

    let ext = stored_extraction(&db, &id);
    let cov = ext.coverage.clone().unwrap();
    guard_held(&server, 131072);
    // 40 pages of about 2.4 KB fit the 131072 token budget (about 380 KB) in a single window.
    assert_eq!(cov.windows_total, 1);
    assert_eq!(cov.windows_ok, 1);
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
        thin_pages: vec![],
        split_edges: vec![],
        notes: vec![],
    };
    assert_eq!(c(&[1, 2, 3], 3, true).line(), "Read all 3 pages");
    assert_eq!(c(&[1], 1, true).line(), "Read all 1 page");
    assert_eq!(c(&[1, 2, 3, 5, 7, 8], 12, false).line(), "Read pages 1-3, 5, 7-8 of 12");
    let unpaged = Coverage { paged: false, page_count: 0, ..c(&[], 0, true) };
    assert_eq!(unpaged.line(), "Read the stored text; pages could not be checked");
    let partial = Coverage { windows_total: 2, windows_ok: 1, complete: false, ..unpaged };
    assert_eq!(partial.line(), "Read part of the stored text; pages could not be checked");
    // Stored by an older app, which overlooked the part that failed.
    let failed = Coverage { windows_total: 5, windows_ok: 4, ..c(&[1, 2, 3], 3, true) };
    assert_eq!(failed.line(), "Read pages 1-3 of 3. Part of the reading brought no usable answer. Run the analysis again.");
    assert!(!failed.is_whole() && c(&[1, 2, 3], 3, true).is_whole());
    let thin = Coverage { thin_pages: vec![2], split_edges: vec![1], ..c(&[1, 2, 3], 3, false) };
    assert!(thin.line().contains("Page 2 has very little text; it may be a scan."));
    let all_thin = Coverage { thin_pages: vec![2], ..c(&[1, 2, 3], 3, true) };
    assert_eq!(all_thin.line(), "Went through all 3 pages. Page 2 has very little text; it may be a scan.");
    assert!(thin.line().contains("after page 1 may have been cut in two"));
}


