use async_trait::async_trait;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

use crate::error::{AppError, AppResult};
use super::context;
use super::http::{client_for, refuse_redirect};
use super::prompts;
use super::provider::AiProvider;
use super::types::*;

pub struct OllamaProvider {
    pub(super) client: Client,
    base_url: String,
    model: String,
    /// The model's context limit, read once from `/api/show`.
    limit: Mutex<Option<usize>>,
    /// Set once the server is known to be new enough (0.12.6 or later).
    version_ok: Mutex<bool>,
}

const EXTRACT_PREDICT: usize = 4096;
const TEXT_PREDICT: usize = 2048;

#[derive(Serialize)]
struct OllamaRequest {
    model: String,
    prompt: String,
    system: String,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    /// Overflow must be an error, never a silent cut.
    truncate: bool,
    shift: bool,
    options: OllamaOptions,
}

#[derive(Serialize)]
struct OllamaOptions {
    temperature: f64,
    num_predict: i32,
    num_ctx: i32,
}

#[derive(Deserialize)]
struct OllamaResponse {
    response: String,
    #[serde(default)]
    prompt_eval_count: Option<usize>,
    #[serde(default)]
    done_reason: Option<String>,
}

/// Reads the context limit out of an `/api/show` reply: the `model_info` key that ends in
/// `.context_length` (for example `llama.context_length`).
pub(crate) fn context_limit_from_show(body: &serde_json::Value) -> Option<usize> {
    body.get("model_info")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.ends_with(".context_length"))
        .and_then(|(_, v)| v.as_u64())
        .map(|v| v as usize)
}

/// What the model counted must fit: the counted prompt plus the reply allowance may not be more
/// than `num_ctx`. If it is, the prompt did not fit (an Ollama that does not know `truncate` cuts
/// it silently), so the answer cannot be trusted.
pub(crate) fn check_counts(prompt_eval_count: Option<usize>, num_ctx: usize, num_predict: usize) -> AppResult<()> {
    let Some(counted) = prompt_eval_count else {
        return Err(AppError::AiProvider(
            "This Ollama did not say how many prompt tokens it read, and its version is not known, so the answer cannot be checked. Please update Ollama.".to_string(),
        ));
    };
    if counted + num_predict > num_ctx {
        return Err(AppError::AiProvider(format!(
            "The model counted {counted} prompt tokens, so the prompt and the {num_predict} token reply do not fit its context of {num_ctx}. The answer may be cut off."
        )));
    }
    Ok(())
}

/// `truncate` and `shift` are only known from this Ollama version on; before it a long prompt can
/// be cut without any error.
const MIN_OLLAMA: (u32, u32, u32) = (0, 12, 6);

/// "0.12.6" or "0.13.0-rc1" as numbers; `None` when it is not a version.
pub(crate) fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let core = v.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

impl OllamaProvider {
    pub fn new(base_url: String, model: String) -> Self {
        // Ollama answers a path that starts with two slashes with a redirect.
        let base_url = base_url.trim().trim_end_matches('/').to_string();
        Self {
            client: client_for(&base_url),
            base_url,
            model,
            limit: Mutex::new(None),
            version_ok: Mutex::new(false),
        }
    }

    /// The address for one request. Without a host, "http:" and "/api/version" together would name a
    /// machine called "api", and that would get the contract.
    fn url(&self, path: &str) -> AppResult<String> {
        let full = Url::parse(&self.base_url)
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
        if !full {
            return Err(AppError::AiProvider(
                "The Ollama address in Settings is not complete. It must start with http:// or https:// and name a computer, for example http://localhost:11434. Nothing was sent.".to_string(),
            ));
        }
        Ok(format!("{}{path}", self.base_url))
    }

    /// Refuse an Ollama older than 0.12.6. `Ok(true)` means the server is known to understand
    /// `truncate`, so its own error and `done_reason` can be relied on (the second value says whether the
    /// server answered at all). `Ok((false, _))` means the version
    /// is not known (the server did not answer, or a source build reports 0.0.0): nothing is blocked,
    /// but the model's own prompt count is checked after the reply.
    async fn check_version(&self) -> AppResult<(bool, bool)> {
        if *self.version_ok.lock().expect("version lock poisoned") {
            return Ok((true, true));
        }
        let url = self.url("/api/version")?;
        let reply = self.client.get(&url).send().await.ok();
        if let Some(r) = &reply {
            refuse_redirect(r, "/api/version")?;
        }
        let version = async {
            let body: serde_json::Value = reply?.json().await.ok()?;
            body.get("version")?.as_str().map(|s| s.to_string())
        }
        .await;
        let Some(text) = version else { return Ok((false, false)) };
        match parse_version(&text) {
            // A build from source reports 0.0.0: it is not "too old", it is unknown.
            Some((0, 0, 0)) | None => Ok((false, true)),
            Some(v) if v < MIN_OLLAMA => Err(AppError::AiProvider(format!(
                "This Ollama is version {text}. Versions before 0.12.6 can cut a long contract without saying so, so it is not used. Please update Ollama."
            ))),
            Some(_) => {
                *self.version_ok.lock().expect("version lock poisoned") = true;
                Ok((true, true))
            }
        }
    }

    /// The model's context limit, or `None` when `/api/show` did not say. Only a limit that was
    /// read is remembered, so a server that was busy once is asked again next time.
    async fn model_limit(&self) -> Option<usize> {
        if let Some(l) = *self.limit.lock().expect("limit lock poisoned") {
            return Some(l);
        }
        let url = self.url("/api/show").ok()?;
        let found = async {
            let resp = self
                .client
                .post(&url)
                .json(&serde_json::json!({ "model": self.model }))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body: serde_json::Value = resp.json().await.ok()?;
            context_limit_from_show(&body)
        }
        .await;
        if let Some(limit) = found {
            *self.limit.lock().expect("limit lock poisoned") = Some(limit);
        }
        found
    }

    /// One call, with the same guard everywhere: num_ctx from the estimate and the model's limit,
    /// truncate and shift off, and a refusal before sending if the call cannot fit. When the limit
    /// is not known nothing is refused for size; the model's own count is checked afterwards.
    async fn generate(
        &self,
        system: &str,
        prompt: &str,
        json: bool,
        temperature: f64,
        num_predict: usize,
    ) -> AppResult<String> {
        let (truncate_known, version_answered) = self.check_version().await?;
        let limit = self.model_limit().await;
        if !truncate_known && limit.is_none() && !version_answered {
            return Err(AppError::AiProvider(
                "Ollama did not answer questions about its version or the model, so the app cannot tell whether the text fits. Check that Ollama is running and the model name is right.".to_string(),
            ));
        }
        let prompt_bytes = system.len() + prompt.len();
        let plan = match limit {
            Some(l) => context::plan(prompt_bytes, num_predict, l),
            None => context::plan_unknown(prompt_bytes, num_predict),
        };
        if !plan.fits {
            let l = limit.unwrap_or(0);
            return Err(AppError::AiProvider(if l <= num_predict + 512 {
                format!(
                    "This model's context ({l} tokens) is too small for the {num_predict} token replies this app asks for. Choose a model with a larger context."
                )
            } else {
                format!(
                    "This text is too long for the model: it needs about {} tokens and the model holds {l}",
                    plan.need
                )
            }));
        }
        let mut request = OllamaRequest {
            model: self.model.clone(),
            prompt: prompt.to_string(),
            system: system.to_string(),
            stream: false,
            format: json.then(|| "json".to_string()),
            truncate: false,
            shift: false,
            options: OllamaOptions {
                temperature,
                num_predict: num_predict as i32,
                num_ctx: plan.num_ctx as i32,
            },
        };

        let url = self.url("/api/generate")?;
        let mut num_ctx = plan.num_ctx;
        // The headroom in num_ctx is a guess. When Ollama says the prompt did not fit (a 400 that
        // names the context length, or a prompt count that with the reply allowance is above
        // num_ctx) and num_ctx is below the model's known limit, the call is repeated once with
        // num_ctx at the limit. A reply that merely reached our own reply allowance is not
        // repeated: a second try would stop at the same place.
        let mut first_reason: Option<String> = None;
        loop {
            request.options.num_ctx = num_ctx as i32;
            let retry_to = match limit {
                Some(l) if first_reason.is_none() && num_ctx < l => Some(l),
                _ => None,
            };
            let fail = |reason: String| -> AppError {
                AppError::AiProvider(match &first_reason {
                    Some(first) => format!("{reason} The first try had failed too: {first}"),
                    None => reason,
                })
            };
            let response = self
                .client
                .post(&url)
                .json(&request)
                .send()
                .await
                .map_err(|e| fail(format!("Ollama connection failed: {e}")))?;

            refuse_redirect(&response, "/api/generate")?;
            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                let reason = format!("Ollama returned {status}: {body}");
                if let Some(l) = retry_to {
                    if status.as_u16() == 400 && body.to_lowercase().contains("context") {
                        first_reason = Some(reason);
                        num_ctx = l;
                        continue;
                    }
                }
                return Err(fail(reason));
            }

            let ollama_resp: OllamaResponse = response
                .json()
                .await
                .map_err(|e| fail(format!("Failed to parse Ollama response: {e}")))?;

            // From 0.12.6 on, Ollama itself refuses a prompt that does not fit (truncate is false).
            // Only where the version is unknown is the model's own count checked.
            if !truncate_known {
                if let Err(e) = check_counts(ollama_resp.prompt_eval_count, num_ctx, num_predict) {
                    if let (Some(l), Some(_)) = (retry_to, ollama_resp.prompt_eval_count) {
                        first_reason = Some(e.to_string());
                        num_ctx = l;
                        continue;
                    }
                    return Err(fail(e.to_string()));
                }
            }
            if ollama_resp.done_reason.as_deref() == Some("length") {
                let reason = "The model stopped at its length limit, so its answer is incomplete.".to_string();
                let ran_out_of_room = ollama_resp
                    .prompt_eval_count
                    .is_some_and(|counted| counted + num_predict > num_ctx);
                if let (Some(l), true) = (retry_to, ran_out_of_room) {
                    first_reason = Some(reason);
                    num_ctx = l;
                    continue;
                }
                return Err(fail(reason));
            }
            return Ok(ollama_resp.response);
        }
    }

    async fn generate_json(&self, system: &str, prompt: &str) -> AppResult<String> {
        self.generate(system, prompt, true, 0.1, EXTRACT_PREDICT).await
    }

    async fn generate_text(&self, system: &str, prompt: &str) -> AppResult<String> {
        self.generate(system, prompt, false, 0.3, TEXT_PREDICT).await
    }
}

fn parse_extraction_response(json_str: &str) -> AppResult<ExtractionResponse> {
    #[derive(Deserialize)]
    struct RawExtraction {
        parties: Option<Vec<String>>,
        effective_date: Option<String>,
        termination_date: Option<String>,
        clauses: Option<Vec<RawClause>>,
        contract_type: Option<String>,
    }

    #[derive(Deserialize)]
    struct RawClause {
        clause_type: Option<String>,
        title: Option<String>,
        text: Option<String>,
        section_reference: Option<String>,
        importance: Option<String>,
    }

    let raw: RawExtraction = serde_json::from_str(json_str)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse extraction JSON: {e}\nRaw: {json_str}")))?;

    let clauses = raw
        .clauses
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.text.is_some() && c.clause_type.is_some())
        .map(|c| {
            let ct = c.clause_type.unwrap_or_default();
            ExtractedClause {
            clause_type: ct.clone(),
            title: c.title.unwrap_or_else(|| ct.clone()),
            text: c.text.unwrap_or_default(),
            section_reference: c.section_reference,
            importance: c.importance.unwrap_or_else(|| "medium".to_string()),
        }})
        .collect();

    Ok(ExtractionResponse {
        parties: raw.parties.unwrap_or_default(),
        effective_date: raw.effective_date,
        termination_date: raw.termination_date,
        clauses,
        contract_type: raw.contract_type.unwrap_or_default(),
        raw_json: json_str.to_string(),
        coverage: None,
        unconfirmed_types: Vec::new(),
    })
}

/// `about_absence` as the model wrote it. A real true/false is taken; the text "true" or "false"
/// is taken too. Anything else (a number, null, a sentence) counts as not said, so one odd value
/// never rejects the whole answer.
fn lenient_bool(v: Option<&serde_json::Value>) -> Option<bool> {
    match v? {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::String(s) => match s.trim().to_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn parse_risk_response(json_str: &str) -> AppResult<RiskAssessmentResponse> {
    #[derive(Deserialize)]
    struct RawRisk {
        overall_score: Option<i32>,
        risk_level: Option<String>,
        flags: Option<Vec<RawFlag>>,
        summary: Option<String>,
    }

    #[derive(Deserialize)]
    struct RawFlag {
        category: Option<String>,
        severity: Option<String>,
        description: Option<String>,
        clause_reference: Option<String>,
        suggestion: Option<String>,
        about_absence: Option<serde_json::Value>,
    }

    let raw: RawRisk = serde_json::from_str(json_str)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse risk JSON: {e}\nRaw: {json_str}")))?;

    let score = raw.overall_score.filter(|score| (0..=100).contains(score)).ok_or_else(|| {
        AppError::AiProvider("The model gave no score from 0 to 100, so no score is shown. Try again or use another model.".to_string())
    })?;
    let word = raw.risk_level.unwrap_or_default();
    let summary = raw.summary.unwrap_or_else(|| "Risk assessment completed.".to_string());
    let by_score = level_of(score, "");
    let summary = match level_named(&word) {
        Some(named) if named != by_score => format!(
            "The model contradicts itself: it gave the score {score}, which is {by_score}, and called the risk \"{}\". The worse of the two is shown. {summary}",
            word.trim()
        ),
        None if !word.trim().is_empty() => format!(
            "The model called the risk \"{}\", a word this app does not know. The level shown is the one of the score. {summary}",
            word.trim()
        ),
        _ => summary,
    };

    Ok(RiskAssessmentResponse {
        overall_score: score,
        risk_level: level_of(score, &word).to_string(),
        flags: raw
            .flags
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.description.is_some())
            .map(|f| RiskFlag {
                about_absence: lenient_bool(f.about_absence.as_ref()),
                category: f.category.unwrap_or_else(|| "other".to_string()),
                severity: f.severity.unwrap_or_else(|| "medium".to_string()),
                description: f.description.unwrap_or_default(),
                clause_reference: f.clause_reference,
                suggestion: f.suggestion,
            })
            .collect(),
        summary,
    })
}

#[async_trait]
impl AiProvider for OllamaProvider {
    fn name(&self) -> &str {
        "ollama"
    }

    async fn text_budget_bytes(&self, contract_type: &ContractType) -> AppResult<Option<usize>> {
        let limit = self.model_limit().await.unwrap_or(context::FALLBACK_LIMIT);
        let scaffold = prompts::extraction_system_prompt(contract_type).len()
            + prompts::extraction_user_prompt("", contract_type).len();
        Ok(Some(context::text_budget_bytes(limit, EXTRACT_PREDICT, scaffold)))
    }

    async fn extract_clauses(
        &self,
        text: &str,
        contract_type: &ContractType,
    ) -> AppResult<ExtractionResponse> {
        let system = prompts::extraction_system_prompt(contract_type);
        let prompt = prompts::extraction_user_prompt(text, contract_type);
        let response = self.generate_json(&system, &prompt).await?;
        parse_extraction_response(&response)
    }

    async fn score_risk(
        &self,
        extraction: &ExtractionResponse,
        contract_type: &ContractType,
    ) -> AppResult<RiskAssessmentResponse> {
        let system = prompts::risk_system_prompt().to_string();
        let extraction_json = prompts::prompt_json(extraction)
            .map_err(|e| AppError::AiProvider(format!("Failed to serialize extraction: {e}")))?;
        let prompt = prompts::risk_user_prompt(extraction, &extraction_json, contract_type);
        let response = self.generate_json(&system, &prompt).await?;
        parse_risk_response(&response)
    }

    async fn generate_summary(
        &self,
        extraction: &ExtractionResponse,
        risk: &RiskAssessmentResponse,
    ) -> AppResult<String> {
        let system = prompts::summary_system_prompt().to_string();
        let extraction_json = prompts::prompt_json(extraction)
            .map_err(|e| AppError::AiProvider(format!("Failed to serialize extraction: {e}")))?;
        let risk_json = serde_json::to_string_pretty(risk)
            .map_err(|e| AppError::AiProvider(format!("Failed to serialize risk: {e}")))?;
        let prompt = prompts::summary_user_prompt(extraction, &extraction_json, &risk_json);
        self.generate_text(&system, &prompt).await
    }
}

// Public wrappers for shared parsing logic
pub fn parse_extraction_response_public(json_str: &str) -> AppResult<ExtractionResponse> {
    parse_extraction_response(json_str)
}

pub fn parse_risk_response_public(json_str: &str) -> AppResult<RiskAssessmentResponse> {
    parse_risk_response(json_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_extraction_response() {
        let json = r#"{
            "parties": ["Acme Corp", "Globex Inc"],
            "effective_date": "2024-01-01",
            "termination_date": null,
            "clauses": [
                {
                    "clause_type": "confidentiality",
                    "title": "Confidentiality",
                    "text": "All information shared shall be kept confidential.",
                    "section_reference": "Section 3",
                    "importance": "high"
                },
                {
                    "clause_type": "governing_law",
                    "title": "Governing Law",
                    "text": "This agreement shall be governed by the laws of California.",
                    "section_reference": "Section 8",
                    "importance": "medium"
                }
            ],
            "contract_type": "nda"
        }"#;

        let result = parse_extraction_response(json).unwrap();
        assert_eq!(result.parties.len(), 2);
        assert_eq!(result.parties[0], "Acme Corp");
        assert_eq!(result.clauses.len(), 2);
        assert_eq!(result.clauses[0].clause_type, "confidentiality");
        assert_eq!(result.effective_date, Some("2024-01-01".to_string()));
    }

    #[test]
    fn test_parse_extraction_with_missing_fields() {
        let json = r#"{
            "parties": ["A"],
            "clauses": [
                {"clause_type": "test", "text": "some text"},
                {"clause_type": null, "text": null}
            ]
        }"#;

        let result = parse_extraction_response(json).unwrap();
        assert_eq!(result.parties.len(), 1);
        assert_eq!(result.clauses.len(), 1);
    }

    #[test]
    fn test_parse_risk_response() {
        let json = r#"{
            "overall_score": 72,
            "risk_level": "high",
            "flags": [
                {
                    "category": "indemnification",
                    "severity": "high",
                    "description": "No indemnification cap specified",
                    "clause_reference": "Section 5",
                    "suggestion": "Add a reasonable cap"
                }
            ],
            "summary": "This contract has significant risk."
        }"#;

        let result = parse_risk_response(json).unwrap();
        assert_eq!(result.overall_score, 72);
        assert_eq!(result.risk_level, "high");
        assert_eq!(result.flags.len(), 1);
    }

    #[test]
    fn test_parse_risk_defaults() {
        let result = parse_risk_response(r#"{"overall_score": 50}"#).unwrap();
        assert_eq!((result.overall_score, result.risk_level.as_str(), result.summary.as_str()), (50, "medium", "Risk assessment completed."));
        for without in [r#"{"flags": []}"#, r#"{"risk_level": "high"}"#, r#"{"overall_score": 850}"#, r#"{"overall_score": -1}"#] {
            assert!(parse_risk_response(without).unwrap_err().to_string().contains("no score from 0 to 100"), "{without}");
        }
    }

    #[test]
    fn the_worse_of_score_and_word_is_shown_and_a_contradiction_is_said() {
        for (score, word, level, agree) in [
            (0, "low", "low", true),
            (10, "Low risk", "low", true),
            (10, "minimal", "low", true),
            (50, "MODERATE", "medium", true),
            (50, "medium-risk", "medium", true),
            (90, "Severe", "high", true),
            (90, "very high", "high", true),
            (5, "Very low risk", "low", true),
            (50, "low/medium", "medium", true),
            (50, "Low to moderate risk", "medium", true),
            (20, "medium-high", "high", false),
            (20, "moderate risk", "medium", false),
            (33, "Low ", "low", true),
            (34, "low", "medium", false),
            (66, "medium", "medium", true),
            (67, "low", "high", false),
            (85, "low", "high", false),
            (8, "high", "high", false),
            (8, "medium", "medium", false),
            (8, "critical", "high", false),
            (40, "", "medium", true),
        ] {
            let answer = parse_risk_response(&format!(r#"{{"overall_score": {score}, "risk_level": "{word}", "summary": "Fine."}}"#)).unwrap();
            assert_eq!((answer.risk_level.as_str(), answer.summary == "Fine."), (level, agree), "{score} {word}: {}", answer.summary);
            assert_eq!(answer.summary.contains("contradicts itself"), !agree, "{score} {word}");
        }
        for (score, word, level) in [(8, "elevated", "low"), (50, "not high", "medium"), (90, "to", "high")] {
            let answer = parse_risk_response(&format!(r#"{{"overall_score": {score}, "risk_level": "{word}"}}"#)).unwrap();
            assert_eq!(answer.risk_level, level);
            assert!(answer.summary.contains(&format!("\"{word}\", a word this app does not know")) && !answer.summary.contains("contradicts"), "{}", answer.summary);
        }
    }

    #[test]
    fn test_parse_invalid_json() {
        let result = parse_extraction_response("not json");
        assert!(result.is_err());
    }

    fn about(v: &str) -> Option<bool> {
        let json = format!(r#"{{"overall_score": 1, "flags": [{{"description": "d", "about_absence": {v}}}]}}"#);
        parse_risk_response(&json).unwrap().flags[0].about_absence
    }

    #[test]
    fn about_absence_is_read_leniently_and_never_rejects_the_answer() {
        assert_eq!(about("true"), Some(true));
        assert_eq!(about("false"), Some(false));
        assert_eq!(about(r#""true""#), Some(true), "text is accepted");
        assert_eq!(about(r#" "False ""#), Some(false));
        assert_eq!(about("1"), None, "a number is not said");
        assert_eq!(about("null"), None);
        assert_eq!(about(r#""maybe""#), None);
        let missing = parse_risk_response(r#"{"overall_score": 1, "flags": [{"description": "d"}]}"#).unwrap();
        assert_eq!(missing.flags[0].about_absence, None, "a missing field is not said");
    }
}
