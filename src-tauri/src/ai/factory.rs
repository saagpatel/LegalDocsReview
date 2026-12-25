use std::sync::Arc;

use super::until_changed::{UntilChanged, CHOICE};
use super::{claude::ClaudeProvider, ollama::OllamaProvider, openai::OpenAiProvider, AiProvider};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};

/// Who gets the contract, as chosen in Settings. The address and the model belong to it for Ollama,
/// because some models pass the contract on.
#[derive(Debug, PartialEq)]
pub enum Recipient {
    Ollama { url: String, model: String },
    Other(String),
}

/// The choice in Settings as the window shows it. The address and the model are kept, also while
/// another provider is in use.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderChoice {
    pub provider: String,
    pub ollama_url: String,
    pub ollama_model: String,
}

fn chosen_provider(conn: &rusqlite::Connection) -> AppResult<String> {
    Ok(settings::get(conn, "ai_provider")?.unwrap_or_else(|| "ollama".to_string()))
}

/// Address and model.
fn chosen_ollama(conn: &rusqlite::Connection) -> AppResult<(String, String)> {
    let url = settings::get(conn, "ollama_url")?.unwrap_or_else(|| "http://localhost:11434".to_string());
    let model = settings::get(conn, "ollama_model")?.unwrap_or_else(|| "llama3".to_string());
    Ok((url, model))
}

/// Give this and `recipient` the connection out of one database lock, so that all parts belong together.
pub fn stored_choice(conn: &rusqlite::Connection) -> AppResult<ProviderChoice> {
    let (ollama_url, ollama_model) = chosen_ollama(conn)?;
    Ok(ProviderChoice { provider: chosen_provider(conn)?, ollama_url, ollama_model })
}

pub fn recipient(conn: &rusqlite::Connection) -> AppResult<Recipient> {
    Ok(match chosen_provider(conn)? {
        name if name == "ollama" => {
            let (url, model) = chosen_ollama(conn)?;
            Recipient::Ollama { url, model }
        }
        name => Recipient::Other(name),
    })
}

/// The provider chosen in Settings. Everything that sends something asks here for it. It stops as
/// soon as another one is chosen.
pub fn create_provider(db: &Database) -> AppResult<Arc<dyn AiProvider>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let provider: Box<dyn AiProvider> = match recipient(&conn)? {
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
    Ok(Arc::new(UntilChanged::new(provider, CHOICE.clone())))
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
