use tauri::State;

use crate::ai::{recipient, Choice, CHOICE};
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
    store(&db, &key, &value, &CHOICE)
}

/// Store a setting. When it changes who gets the contract, everything that still runs with the old
/// choice is stopped. The database stays locked until then, so nothing new starts in between.
fn store(db: &Database, key: &str, value: &str, choice: &Choice) -> AppResult<()> {
    choice.change(|tell| {
        let conn = db.conn.lock().expect("db lock poisoned");
        let before = recipient(&conn)?;
        settings::set(&conn, key, value)?;
        // It is stored now. A choice that cannot be read any more may be another one.
        if !recipient(&conn).is_ok_and(|now| now == before) {
            tell();
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_who_gets_the_contract_stops_what_runs() {
        let db = Database::in_memory().unwrap();
        let stops = |key: &str, value: &str| {
            let choice = Choice::default();
            let news = choice.subscribe();
            store(&db, key, value, &choice).unwrap();
            news.has_changed().unwrap()
        };
        assert!(!stops("ai_provider", "ollama"), "the same as before, when nothing was stored");
        assert!(stops("ollama_model", "x:cloud"));
        assert!(!stops("ollama_model", "x:cloud"));
        assert!(stops("ollama_url", "http://192.168.1.20:11434"));
        assert!(stops("ai_provider", "claude"));
        assert!(!stops("ollama_url", "http://localhost:11434"), "Ollama is not in use");
        assert!(!stops("claude_api_key", "made up"));
    }

    #[test]
    fn a_choice_that_is_stored_but_cannot_be_read_stops_what_runs() {
        let db = Database::in_memory().unwrap();
        // What is stored turns into something that is no text.
        let spoil = "CREATE TRIGGER spoil AFTER INSERT ON settings BEGIN UPDATE settings SET value = x'ff' WHERE key = NEW.key; END;";
        db.conn.lock().unwrap().execute_batch(spoil).unwrap();
        let choice = Choice::default();
        let news = choice.subscribe();
        store(&db, "ai_provider", "claude", &choice).unwrap();
        assert!(recipient(&db.conn.lock().unwrap()).is_err());
        assert!(news.has_changed().unwrap());
    }
}
