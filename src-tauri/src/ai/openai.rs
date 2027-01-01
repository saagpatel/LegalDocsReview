use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Instant;

use crate::error::{AppError, AppResult};
use super::http::{client_for, error_message, request_failed, ONLINE_ANSWER};
use super::prompts;
use super::provider::AiProvider;
use super::types::*;

const API_URL: &str = "https://api.openai.com/v1/chat/completions";
const DEFAULT_MODEL: &str = "gpt-6-luna";

pub struct OpenAiProvider {
    pub(super) client: Client,
    api_key: String,
    model: String,
}

#[derive(Serialize)]
struct OpenAiRequest {
    model: String,
    messages: Vec<OpenAiMessage>,
    temperature: f64,
    max_completion_tokens: i32,
    response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: String,
}

#[derive(Serialize)]
struct OpenAiMessage {
    role: String,
    content: String,
}

#[derive(Deserialize)]
struct OpenAiResponse {
    choices: Vec<OpenAiChoice>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiMessageResponse,
}

#[derive(Deserialize)]
struct OpenAiMessageResponse {
    content: Option<String>,
}

impl OpenAiProvider {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        Self {
            client: client_for(API_URL, ONLINE_ANSWER),
            api_key,
            model: model.unwrap_or_else(|| DEFAULT_MODEL.to_string()),
        }
    }

    fn request(&self, system: &str, prompt: &str, max_tokens: i32, json_mode: bool) -> OpenAiRequest {
        OpenAiRequest {
            model: self.model.clone(),
            messages: vec![
                OpenAiMessage {
                    role: "system".to_string(),
                    content: system.to_string(),
                },
                OpenAiMessage {
                    role: "user".to_string(),
                    content: prompt.to_string(),
                },
            ],
            temperature: if json_mode { 0.1 } else { 0.3 },
            max_completion_tokens: max_tokens,
            response_format: if json_mode {
                Some(ResponseFormat {
                    r#type: "json_object".to_string(),
                })
            } else {
                None
            },
            // The default model reasons unless told not to, refuses `temperature` while it does, and
            // spends the token limit on it. A model chosen by hand keeps its own default.
            reasoning_effort: (self.model == DEFAULT_MODEL).then_some("none"),
        }
    }

    async fn call_api(&self, system: &str, prompt: &str, max_tokens: i32, json_mode: bool) -> AppResult<String> {
        let request = self.request(system, prompt, max_tokens, json_mode);

        let since = Instant::now();
        let response = self
            .client
            .post(API_URL)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|e| request_failed("OpenAI connection failed", &e, since, ONLINE_ANSWER))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = error_message("OpenAI", response, since, ONLINE_ANSWER).await?;
            return Err(AppError::AiProvider(format!(
                "OpenAI returned {status}: {body}"
            )));
        }

        let oai_resp: OpenAiResponse = response.json().await
            .map_err(|e| request_failed("Failed to parse OpenAI response", &e, since, ONLINE_ANSWER))?;

        oai_resp
            .choices
            .first()
            .and_then(|c| c.message.content.clone())
            .ok_or_else(|| AppError::AiProvider("Empty response from OpenAI".to_string()))
    }
}

#[async_trait]
impl AiProvider for OpenAiProvider {
    fn name(&self) -> &str {
        "openai"
    }

    async fn extract_clauses(
        &self,
        text: &str,
        contract_type: &ContractType,
    ) -> AppResult<ExtractionResponse> {
        let system = prompts::extraction_system_prompt(contract_type);
        let prompt = prompts::extraction_user_prompt(text, contract_type);
        let response = self.call_api(&system, &prompt, 4096, true).await?;
        super::ollama::parse_extraction_response_public(&response)
    }

    async fn score_risk(
        &self,
        extraction: &ExtractionResponse,
        contract_type: &ContractType,
    ) -> AppResult<RiskAssessmentResponse> {
        let system = prompts::risk_system_prompt().to_string();
        let extraction_json = prompts::prompt_json(extraction)
            .map_err(|e| AppError::AiProvider(format!("Serialize error: {e}")))?;
        let prompt = prompts::risk_user_prompt(extraction, &extraction_json, contract_type);
        let response = self.call_api(&system, &prompt, 2048, true).await?;
        super::ollama::parse_risk_response_public(&response)
    }

    async fn generate_summary(
        &self,
        extraction: &ExtractionResponse,
        risk: &RiskAssessmentResponse,
    ) -> AppResult<String> {
        let system = prompts::summary_system_prompt().to_string();
        let extraction_json = prompts::prompt_json(extraction)
            .map_err(|e| AppError::AiProvider(format!("Serialize error: {e}")))?;
        let risk_json = serde_json::to_string_pretty(risk)
            .map_err(|e| AppError::AiProvider(format!("Serialize error: {e}")))?;
        let prompt = prompts::summary_user_prompt(extraction, &extraction_json, &risk_json);
        self.call_api(&system, &prompt, 2048, false).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(model: Option<&str>) -> serde_json::Value {
        let provider = OpenAiProvider::new("made-up".into(), model.map(str::to_string));
        serde_json::to_value(provider.request("system", "user", 64, true)).unwrap()
    }

    #[test]
    fn the_default_model_is_asked_not_to_reason() {
        let body = sent(None);
        assert_eq!(body["model"], "gpt-6-luna");
        assert_eq!(body["reasoning_effort"], "none");
        assert_eq!(body["temperature"], 0.1);
        assert_eq!(body["max_completion_tokens"], 64);
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn a_model_chosen_by_hand_keeps_its_own_reasoning() {
        let body = sent(Some("another-model"));
        assert_eq!(body["model"], "another-model");
        assert!(body.get("reasoning_effort").is_none());
    }
}
