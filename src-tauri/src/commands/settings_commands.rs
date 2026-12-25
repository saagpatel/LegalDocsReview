use tauri::State;

use crate::ai::{recipient, stop_what_is_running};
use crate::db::Database;
use crate::db::settings;
use crate::error::AppResult;

#[tauri::command]
pub async fn get_setting(
    db: State<'_, Database>,
    key: String,
) -> AppResult<Option<String>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    settings::get(&conn, &key)
}

#[tauri::command]
pub async fn set_setting(
    db: State<'_, Database>,
    key: String,
    value: String,
) -> AppResult<()> {
    store(&db, &key, &value, stop_what_is_running)
}

/// Store a setting. When it changes who gets the contract, everything that still runs with the old
/// choice is stopped, before the change can be seen.
fn store(db: &Database, key: &str, value: &str, stop: impl FnOnce()) -> AppResult<()> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let before = recipient(&conn)?;
    settings::set(&conn, key, value)?;
    if recipient(&conn)? != before {
        stop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_who_gets_the_contract_stops_what_runs() {
        let db = Database::in_memory().unwrap();
        let stops = |key: &str, value: &str| {
            let mut stopped = false;
            store(&db, key, value, || stopped = true).unwrap();
            stopped
        };
        assert!(!stops("ai_provider", "ollama"), "the same as before, when nothing was stored");
        assert!(stops("ollama_model", "x:cloud"));
        assert!(!stops("ollama_model", "x:cloud"));
        assert!(stops("ollama_url", "http://192.168.1.20:11434"));
        assert!(stops("ai_provider", "claude"));
        assert!(!stops("ollama_url", "http://localhost:11434"), "Ollama is not in use");
        assert!(!stops("claude_api_key", "made up"));
    }
}
