//! Live checks that need a real Ollama, kept ready to run. Ignored by default.
//!
//! Nothing here calls the network unless asked to. Each check is a plain async function that takes
//! the server address and model name, so the same code is proven against the mock server in the
//! normal test run, and run for real with:
//!
//! ```text
//! cd src-tauri
//! LDR_LIVE_OLLAMA_URL=http://localhost:11434 LDR_LIVE_MODEL=llama3 \
//!   LDR_LIVE_LONG_MODEL=<a model with a long context, optional> \
//!   cargo test --locked --lib live_ -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The old model-only comparison lives in this file on purpose: the app no longer contains that
//! prompt, and this is how the old way is still scored against the exact diff on the same fifty edits.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::ai::{AiProvider, ExtractionResponse, OllamaProvider, RiskFlag};
use crate::analysis;
use crate::db::{extractions, risk_assessments, Database};
use crate::testsupport::contracts::*;
use crate::testsupport::edits::{fifty, wrap_paragraphs, PlantedEdit};

// ---- the old model-only comparison, copied from the app before it was removed -----------------

const OLD_SYSTEM: &str = "You are a legal document comparison expert. Compare two contract versions and categorize differences. \
     You MUST respond with valid JSON only — no markdown, no explanations, no preamble.";

const OLD_SCHEMA: &str = r#"{
  "differences": [
    {
      "category": "parties|payment|term|liability|indemnification|confidentiality|termination|other",
      "diff_type": "substantive|formatting",
      "description": "What changed and why it matters",
      "text_a": "Exact text from document A or null",
      "text_b": "Exact text from document B or null",
      "significance": "high|medium|low"
    }
  ],
  "summary": "Overall comparison summary"
}"#;

fn old_user_prompt(text_a: &str, text_b: &str) -> String {
    format!(
        "Compare these two versions of a Lease Agreement and identify all differences.\n\n\
         RULES:\n\
         1. Categorize each difference as \"substantive\" or \"formatting\"\n\
         2. Rate significance as \"high\", \"medium\", or \"low\"\n\
         3. Quote exact text from each document\n\
         4. Respond with ONLY the JSON object below — no other text\n\n\
         JSON Schema:\n{OLD_SCHEMA}\n\n\
         DOCUMENT A:\n---\n{text_a}\n---\n\n\
         DOCUMENT B:\n---\n{text_b}\n---"
    )
}

/// The request the old app sent: only temperature and num_predict, never num_ctx, truncate or shift.
#[derive(Serialize)]
struct OldRequest<'a> {
    model: &'a str,
    prompt: String,
    system: &'a str,
    stream: bool,
    format: &'a str,
    options: serde_json::Value,
}

#[derive(Deserialize, Default)]
struct OldDifference {
    description: Option<String>,
    text_a: Option<String>,
    text_b: Option<String>,
}

#[derive(Deserialize, Default)]
struct OldAnswer {
    differences: Option<Vec<OldDifference>>,
}

/// What the old comparison scored on the fifty planted edits.
#[derive(Debug, Serialize, PartialEq)]
pub struct OldScore {
    pub answered_with_valid_json: bool,
    /// Tokens the model says it read, and why it stopped. A count at or near the default context
    /// (4096) means the old request let Ollama cut the prompt.
    pub prompt_eval_count: Option<u64>,
    pub done_reason: Option<String>,
    /// The model's own list, kept next to the score so the scoring can be checked by eye.
    pub raw_differences: Vec<serde_json::Value>,
    pub differences_listed: usize,
    pub edits_found: usize,
    pub edits_total: usize,
    pub found_by_kind: BTreeMap<String, (usize, usize)>,
}

/// Lower-case words of a text, joined by single spaces and padded, for whole-word searches.
fn bag(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    format!(" {} ", words.join(" "))
}

fn has_words(haystack: &str, words: &str) -> bool {
    haystack.contains(&format!(" {} ", bag(words).trim()))
}

/// An edit counts as found when one listed difference names its paragraph (the heading or the
/// paragraph's amount) and the changed words: the old words on the old side or in the description,
/// or the new words on the new side or in the description. This is generous to the model.
fn edit_found(diffs: &[OldDifference], e: &PlantedEdit, anchor: &str) -> bool {
    diffs.iter().any(|d| {
        let (a, b, desc) = (
            bag(d.text_a.as_deref().unwrap_or("")),
            bag(d.text_b.as_deref().unwrap_or("")),
            bag(d.description.as_deref().unwrap_or("")),
        );
        let everything = format!("{a}{b}{desc}");
        let names_paragraph = has_words(&everything, &e.heading) || (!anchor.is_empty() && has_words(&everything, anchor));
        let old_hit = e.old_words.as_deref().is_some_and(|w| has_words(&a, w) || has_words(&desc, w));
        let new_hit = e.new_words.as_deref().is_some_and(|w| has_words(&b, w) || has_words(&desc, w));
        names_paragraph && (old_hit || new_hit)
    })
}

fn anchor_of(paragraph_a: &str) -> String {
    // The paragraph's own amount: the number before " dollars".
    let words: Vec<&str> = paragraph_a.split_whitespace().collect();
    words.iter().position(|w| *w == "dollars").map(|i| words[i - 1].to_string()).unwrap_or_default()
}

pub fn score_old_answer(raw_json: &str) -> OldScore {
    let case = fifty();
    let raw_differences: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(raw_json)
        .ok()
        .and_then(|v| v.get("differences").and_then(|d| d.as_array().cloned()))
        .unwrap_or_default();
    let parsed: Option<OldAnswer> = serde_json::from_str(raw_json).ok();
    let valid = parsed.is_some();
    let diffs = parsed.and_then(|a| a.differences).unwrap_or_default();
    let mut by_kind: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut found = 0;
    for e in &case.edits {
        let anchor = anchor_of(&case.paragraphs_a[e.index]);
        let ok = edit_found(&diffs, e, &anchor);
        let slot = by_kind.entry(e.kind.to_string()).or_insert((0, 0));
        slot.1 += 1;
        if ok {
            slot.0 += 1;
            found += 1;
        }
    }
    OldScore {
        answered_with_valid_json: valid,
        prompt_eval_count: None,
        done_reason: None,
        raw_differences,
        differences_listed: diffs.len(),
        edits_found: found,
        edits_total: case.edits.len(),
        found_by_kind: by_kind,
    }
}

/// Ask a model the old way, on the same fifty edits, and score the answer.
pub async fn old_comparison_score(url: &str, model: &str) -> Result<OldScore, String> {
    let case = fifty();
    let text_a = case.paragraphs_a.join("\n");
    let text_b = case.paragraphs_b.join("\n");
    let body = OldRequest {
        model,
        prompt: old_user_prompt(&text_a, &text_b),
        system: OLD_SYSTEM,
        stream: false,
        format: "json",
        options: json!({ "temperature": 0.1, "num_predict": 4096 }),
    };
    let resp = reqwest::Client::new()
        .post(format!("{url}/api/generate"))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("could not reach Ollama: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Ollama returned {}", resp.status()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut score = score_old_answer(v["response"].as_str().unwrap_or(""));
    score.prompt_eval_count = v["prompt_eval_count"].as_u64();
    score.done_reason = v["done_reason"].as_str().map(|s| s.to_string());
    Ok(score)
}

/// How many of the fifty edits the new exact diff finds. Needs no model.
pub fn exact_diff_score() -> Result<(usize, usize), String> {
    let case = fifty();
    let a = crate::testsupport::edits::paginate(&wrap_paragraphs(&case.paragraphs_a, 70), 40, "Example Lease (first draft)");
    let b = crate::testsupport::edits::paginate(&wrap_paragraphs(&case.paragraphs_b, 52), 33, "Example Lease (second draft)");
    let to_pages = |p: Vec<Vec<String>>| -> Vec<crate::diff::DiffPage> {
        p.into_iter().enumerate().map(|(i, l)| crate::diff::DiffPage { page: i as u32 + 1, text: l.join("\n") }).collect()
    };
    let d = crate::diff::diff_documents(&to_pages(a), &to_pages(b))?;
    let found = case
        .edits
        .iter()
        .filter(|e| {
            d.changes.iter().any(|c| {
                let para = if e.kind == "delete" { &c.passage_a } else { &c.passage_b };
                para.starts_with(&e.heading)
                    && e.old_words.as_ref().is_none_or(|w| c.text_a.contains(w.as_str()))
                    && e.new_words.as_ref().is_none_or(|w| c.text_b.contains(w.as_str()))
            })
        })
        .count();
    Ok((found, case.edits.len()))
}

// ---- the 40 page planted-sentence check -------------------------------------------------------------

#[derive(Debug)]
pub struct FortyPageReport {
    pub coverage_line: String,
    pub complete: bool,
    pub first: bool,
    pub middle: bool,
    pub last: bool,
    pub missing_flags: usize,
    pub windows_used: i32,
}

impl FortyPageReport {
    /// The promise: all three came back, or the report says it read part and flags nothing missing.
    pub fn judge(&self) -> Result<(), String> {
        if self.windows_used < 1 {
            return Err(format!("no window was read: {self:?}"));
        }
        if self.complete {
            if self.first && self.middle && self.last {
                Ok(())
            } else {
                Err(format!("said it read everything but missed a sentence: {self:?}"))
            }
        } else if !self.coverage_line.starts_with("Read pages") {
            Err(format!("part reading without a part line: {self:?}"))
        } else if self.missing_flags > 0 {
            Err(format!("flagged something missing on a part reading: {self:?}"))
        } else {
            Ok(())
        }
    }
}

pub async fn forty_page_check(url: &str, model: &str, max_windows: usize) -> Result<FortyPageReport, String> {
    let db = Database::in_memory().map_err(|e| e.to_string())?;
    let lines = lease_lines(40, &[(0, PLANT_FIRST), (19, PLANT_MIDDLE), (39, PLANT_LAST)]);
    let id = crate::testsupport::ingest(&db, &format!("live-{max_windows}"), &lines, "lease");
    let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(url.to_string(), model.to_string()));
    let ext = analysis::run_extraction_with(&db, provider.clone(), &id, max_windows).await.map_err(|e| e.to_string())?;
    let risk = analysis::run_risk_assessment(&db, provider, &id, &ext.id).await.map_err(|e| e.to_string())?;
    let stored: ExtractionResponse = serde_json::from_str(&ext.extracted_data).map_err(|e| e.to_string())?;
    let flags: Vec<RiskFlag> = serde_json::from_str(&risk.flags).map_err(|e| e.to_string())?;
    let cov = stored.coverage.clone().ok_or("no coverage recorded")?;
    // Keep the records alive until here; they are read back above.
    let _ = (extractions::list_by_document, risk_assessments::get_by_document);
    let has = |s: &str| stored.clauses.iter().any(|c| c.text.contains(&s[..s.len() - 1]));
    Ok(FortyPageReport {
        coverage_line: cov.line(),
        complete: cov.complete,
        first: has(PLANT_FIRST),
        middle: has(PLANT_MIDDLE),
        last: has(PLANT_LAST),
        missing_flags: flags.iter().filter(|f| analysis::risk_rules::claims_missing(&f.description)).count(),
        windows_used: cov.windows_total,
    })
}

// ---- ready to run, not run here ----------------------------------------------------------------------

fn live_env() -> Option<(String, String)> {
    let url = std::env::var("LDR_LIVE_OLLAMA_URL").ok()?;
    let model = std::env::var("LDR_LIVE_MODEL").unwrap_or_else(|_| "llama3".to_string());
    Some((url, model))
}

#[tokio::test]
#[ignore = "needs a real Ollama: set LDR_LIVE_OLLAMA_URL and LDR_LIVE_MODEL"]
async fn live_forty_pages_default_model() {
    let (url, model) = live_env().expect("set LDR_LIVE_OLLAMA_URL");
    let r = forty_page_check(&url, &model, 12).await.unwrap();
    println!("{r:#?}");
    r.judge().unwrap();
}

#[tokio::test]
#[ignore = "needs a real Ollama: set LDR_LIVE_OLLAMA_URL and LDR_LIVE_MODEL"]
async fn live_forty_pages_windows_forced_to_one_says_read_part() {
    let (url, model) = live_env().expect("set LDR_LIVE_OLLAMA_URL");
    let r = forty_page_check(&url, &model, 1).await.unwrap();
    println!("{r:#?}");
    assert!(!r.complete, "one window cannot cover 40 pages: {r:?}");
    r.judge().unwrap();
}

#[tokio::test]
#[ignore = "needs a real Ollama and a long-context model: set LDR_LIVE_LONG_MODEL"]
async fn live_forty_pages_long_model_brings_all_three_back() {
    let (url, _) = live_env().expect("set LDR_LIVE_OLLAMA_URL");
    let Ok(model) = std::env::var("LDR_LIVE_LONG_MODEL") else {
        println!("SKIPPED: LDR_LIVE_LONG_MODEL is not set, so the long-context check was not run.");
        return;
    };
    let r = forty_page_check(&url, &model, 12).await.unwrap();
    println!("{r:#?}");
    assert!(r.complete && r.first && r.middle && r.last, "{r:?}");
}

#[tokio::test]
#[ignore = "needs a real Ollama: set LDR_LIVE_OLLAMA_URL and LDR_LIVE_MODEL"]
async fn live_old_model_only_comparison_score_on_fifty_edits() {
    let (url, model) = live_env().expect("set LDR_LIVE_OLLAMA_URL");
    let old = old_comparison_score(&url, &model).await.unwrap();
    let (exact_found, total) = exact_diff_score().unwrap();
    println!("OLD model-only comparison, model {model}: {} of {} edits found", old.edits_found, old.edits_total);
    println!("{old:#?}");
    println!("NEW exact comparison, offline: {exact_found} of {total} edits found");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/live-fifty-edit-scores.json");
    let record = json!({
        "model": model,
        "old_model_only": old,
        "new_exact_diff": { "found": exact_found, "total": total },
    });
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&out, serde_json::to_string_pretty(&record).unwrap()).unwrap();
    println!("written to {}", out.display());
    assert_eq!(exact_found, total);
}

// ---- proof that the harness works, against the mock server --------------------------------------------

#[cfg(test)]
mod against_the_mock {
    use super::*;
    use crate::testsupport::mock_ollama::{Handler, MockOllama};

    /// A canned answer that lists the first 20 edits properly, plus noise.
    fn canned_old_answer() -> String {
        let case = fifty();
        let mut diffs: Vec<serde_json::Value> = case
            .edits
            .iter()
            .take(20)
            .map(|e| {
                let a = &case.paragraphs_a[e.index];
                let b = &case.paragraphs_b[e.index];
                json!({"category":"other","diff_type":"substantive","description":format!("Changed in {}", e.heading),"text_a":a,"text_b":b,"significance":"high"})
            })
            .collect();
        diffs.push(json!({"category":"other","diff_type":"formatting","description":"Spacing differs","text_a":null,"text_b":null,"significance":"low"}));
        json!({"differences": diffs, "summary": "Some changes."}).to_string()
    }

    #[tokio::test]
    async fn the_old_comparison_is_asked_the_old_way_and_scored_from_the_answer() {
        let h: Handler = Arc::new(|_| canned_old_answer());
        let server = MockOllama::start(Some(8192), h);
        let score = old_comparison_score(&server.url, "llama3").await.unwrap();
        assert!(score.answered_with_valid_json);
        assert_eq!(score.edits_total, 50);
        assert_eq!(score.edits_found, 20, "{score:?}");
        assert_eq!(score.differences_listed, 21);
        assert_eq!(score.found_by_kind.values().map(|v| v.1).sum::<usize>(), 50);
        assert_eq!(score.found_by_kind.values().map(|v| v.0).sum::<usize>(), 20);

        // The request is the old request: no num_ctx, truncate or shift.
        let req = &server.generate_requests()[0];
        assert!(req["options"].get("num_ctx").is_none());
        assert!(req.get("truncate").is_none() && req.get("shift").is_none());
        assert_eq!(req["options"]["num_predict"], json!(4096));
        assert!(req["prompt"].as_str().unwrap().contains("DOCUMENT B:"));
    }

    #[tokio::test]
    async fn a_model_that_answers_nothing_useful_scores_zero_not_an_error() {
        let h: Handler = Arc::new(|_| "I cannot do that.".to_string());
        let server = MockOllama::start(Some(8192), h);
        let score = old_comparison_score(&server.url, "llama3").await.unwrap();
        assert!(!score.answered_with_valid_json);
        assert_eq!(score.edits_found, 0);
    }

    #[test]
    fn the_exact_diff_finds_all_fifty_on_the_same_case() {
        assert_eq!(exact_diff_score().unwrap(), (50, 50));
    }

    #[test]
    fn a_perfect_old_answer_would_score_fifty() {
        // Guards the scoring rule against being too strict to ever reach 50.
        let case = fifty();
        let diffs: Vec<serde_json::Value> = case
            .edits
            .iter()
            .map(|e| json!({"description": e.heading, "text_a": case.paragraphs_a[e.index], "text_b": case.paragraphs_b[e.index]}))
            .collect();
        let score = score_old_answer(&json!({"differences": diffs}).to_string());
        assert_eq!(score.edits_found, 50);
    }

    #[test]
    fn a_wrong_paragraph_does_not_count() {
        let case = fifty();
        // Edit 0 quoted from a different paragraph.
        let diffs = json!({"differences": [{"description": "x", "text_a": case.paragraphs_a[7], "text_b": case.paragraphs_b[7]}]});
        let score = score_old_answer(&diffs.to_string());
        assert!(score.edits_found <= 1, "{score:?}");
        assert_eq!(score.found_by_kind.get("number").map(|v| v.0), Some(0));
    }

    #[tokio::test]
    async fn the_forty_page_check_judges_a_small_model_and_a_long_one() {
        let planted = [(PLANT_FIRST, "security_deposit"), (PLANT_MIDDLE, "use_restrictions"), (PLANT_LAST, "governing_law")];
        let h = |limit: usize| {
            let handler: Handler = Arc::new(|prompt: &str| {
                if prompt.contains("DOCUMENT TEXT:") {
                    let clauses: Vec<serde_json::Value> = [(PLANT_FIRST, "security_deposit"), (PLANT_MIDDLE, "use_restrictions"), (PLANT_LAST, "governing_law")]
                        .iter()
                        .filter(|(s, _)| prompt.contains(s))
                        .map(|(s, t)| json!({"clause_type": t, "title": t, "text": s, "importance": "high"}))
                        .collect();
                    json!({"parties": [], "clauses": clauses}).to_string()
                } else {
                    json!({"overall_score": 10, "risk_level": "low", "summary": "ok", "flags": [{"category":"indemnification","severity":"high","description":"No indemnification clause found."}]}).to_string()
                }
            });
            MockOllama::start(Some(limit), handler)
        };
        let _ = planted;
        let small = h(8192);
        let r = forty_page_check(&small.url, "llama3", 12).await.unwrap();
        r.judge().unwrap();
        let r1 = forty_page_check(&small.url, "llama3", 1).await.unwrap();
        assert!(!r1.complete && r1.coverage_line.starts_with("Read pages 1-") && r1.missing_flags == 0, "{r1:?}");
        let big = h(131072);
        let rb = forty_page_check(&big.url, "long", 12).await.unwrap();
        assert!(rb.complete && rb.first && rb.middle && rb.last, "{rb:?}");
        rb.judge().unwrap();
    }
}
