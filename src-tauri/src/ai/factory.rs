use std::sync::Arc;

use super::{claude::ClaudeProvider, ollama::OllamaProvider, openai::OpenAiProvider, AiProvider};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};

/// The provider chosen in Settings. Everything that sends something asks here for it.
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

    fn chosen(pairs: &[(&str, &str)]) -> Result<String, String> {
        let db = Database::in_memory().unwrap();
        for (key, value) in pairs {
            settings::set(&db.conn.lock().unwrap(), key, value).unwrap();
        }
        create_provider(&db).map(|p| p.name().to_string()).map_err(|e| e.to_string())
    }

    #[test]
    fn the_provider_follows_settings_and_a_missing_key_is_said() {
        assert_eq!(chosen(&[]).unwrap(), "ollama");
        assert_eq!(chosen(&[("ai_provider", "claude"), ("claude_api_key", "test")]).unwrap(), "claude");
        assert_eq!(chosen(&[("ai_provider", "openai"), ("openai_api_key", "test")]).unwrap(), "openai");
        assert!(chosen(&[("ai_provider", "claude")]).unwrap_err().contains("Claude API key not configured"));
        assert!(chosen(&[("ai_provider", "other")]).unwrap_err().contains("Unknown AI provider"));
    }
}
