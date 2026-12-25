use std::sync::Arc;

use super::until_changed::UntilChanged;
use super::{claude::ClaudeProvider, ollama::OllamaProvider, openai::OpenAiProvider, AiProvider};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};

/// Who gets the contract, as chosen in Settings. The address and the model belong to it for Ollama,
/// because some models pass the contract on.
#[derive(Debug, Clone, PartialEq)]
pub enum Recipient {
    Ollama { url: String, model: String },
    Other(String),
}

pub fn recipient(conn: &rusqlite::Connection) -> AppResult<Recipient> {
    let setting = |key: &str, default: &str| Ok::<_, AppError>(settings::get(conn, key)?.unwrap_or_else(|| default.to_string()));
    Ok(match setting("ai_provider", "ollama")? {
        name if name == "ollama" => {
            Recipient::Ollama { url: setting("ollama_url", "http://localhost:11434")?, model: setting("ollama_model", "llama3")? }
        }
        name => Recipient::Other(name),
    })
}

/// The provider chosen in Settings. Everything that sends something asks here for it. It stops as
/// soon as another one is chosen.
pub fn create_provider(db: &Database) -> AppResult<Arc<dyn AiProvider>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let chosen = recipient(&conn)?;
    let provider: Box<dyn AiProvider> = match chosen.clone() {
        Recipient::Ollama { url, model } => Box::new(OllamaProvider::new(url, model)),
        Recipient::Other(name) if name == "claude" => {
            let api_key = settings::get(&conn, "claude_api_key")?
                .ok_or_else(|| AppError::Validation("Claude API key not configured".to_string()))?;
            Box::new(ClaudeProvider::new(api_key, settings::get(&conn, "claude_model")?))
        }
        Recipient::Other(name) if name == "openai" => {
            let api_key = settings::get(&conn, "openai_api_key")?
                .ok_or_else(|| AppError::Validation("OpenAI API key not configured".to_string()))?;
            Box::new(OpenAiProvider::new(api_key, settings::get(&conn, "openai_model")?))
        }
        Recipient::Other(name) => return Err(AppError::Validation(format!("Unknown AI provider: {name}"))),
    };
    // Still under the lock that a change in Settings needs.
    Ok(Arc::new(UntilChanged::new(provider, chosen, &conn)?))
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
