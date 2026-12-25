//! The one place that turns the saved settings into an AI provider.

use std::sync::Arc;

use super::claude::ClaudeProvider;
use super::openai::OpenAiProvider;
use super::{AiProvider, OllamaProvider};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};

pub fn create_provider(db: &Database) -> AppResult<Arc<dyn AiProvider>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let provider_name = settings::get(&conn, "ai_provider")?
        .unwrap_or_else(|| "ollama".to_string());

    match provider_name.as_str() {
        "ollama" => {
            let url = settings::get(&conn, "ollama_url")?
                .unwrap_or_else(|| "http://localhost:11434".to_string());
            let model = settings::get(&conn, "ollama_model")?
                .unwrap_or_else(|| "llama3".to_string());
            Ok(Arc::new(OllamaProvider::new(url, model)))
        }
        "claude" => {
            let api_key = settings::get(&conn, "claude_api_key")?
                .ok_or_else(|| AppError::Validation("Claude API key not configured".to_string()))?;
            let model = settings::get(&conn, "claude_model")?;
            Ok(Arc::new(ClaudeProvider::new(api_key, model)))
        }
        "openai" => {
            let api_key = settings::get(&conn, "openai_api_key")?
                .ok_or_else(|| AppError::Validation("OpenAI API key not configured".to_string()))?;
            let model = settings::get(&conn, "openai_model")?;
            Ok(Arc::new(OpenAiProvider::new(api_key, model)))
        }
        other => Err(AppError::Validation(format!("Unknown AI provider: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with(pairs: &[(&str, &str)]) -> Database {
        let db = Database::in_memory().unwrap();
        {
            let conn = db.conn.lock().unwrap();
            for (k, v) in pairs {
                settings::set(&conn, k, v).unwrap();
            }
        }
        db
    }

    #[test]
    fn nothing_saved_means_a_local_ollama() {
        let p = create_provider(&db_with(&[])).unwrap();
        assert_eq!(p.name(), "ollama");
    }

    #[test]
    fn each_provider_needs_its_own_key() {
        assert!(create_provider(&db_with(&[("ai_provider", "claude")])).is_err());
        assert!(create_provider(&db_with(&[("ai_provider", "openai")])).is_err());
        assert_eq!(create_provider(&db_with(&[("ai_provider", "claude"), ("claude_api_key", "test-key")])).unwrap().name(), "claude");
        assert_eq!(create_provider(&db_with(&[("ai_provider", "openai"), ("openai_api_key", "test-key")])).unwrap().name(), "openai");
    }

    #[test]
    fn an_unknown_provider_is_refused() {
        let err = create_provider(&db_with(&[("ai_provider", "other")])).err().unwrap();
        assert!(err.to_string().contains("Unknown AI provider"));
    }
}
