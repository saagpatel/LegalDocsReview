use tauri::State;

use crate::ai::{recipient, stored_choice, Choice, ProviderChoice, CHOICE};
use crate::db::Database;
use crate::db::settings;
use crate::error::{AppError, AppResult};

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
    set_one(&db, &key, &value)
}

/// Who gets the contract, as it is stored now.
#[tauri::command]
pub async fn get_provider_choice(db: State<'_, Database>) -> AppResult<ProviderChoice> {
    stored_choice(&db.conn.lock().expect("db lock poisoned"))
}

#[tauri::command]
pub async fn save_provider_choice(db: State<'_, Database>, choice: ProviderChoice) -> AppResult<()> {
    save_choice(&db, &choice, &CHOICE)
}

/// These three say together who gets the contract. One by one they could name somebody nobody chose,
/// such as Ollama at an address from long ago.
const CHOSEN_TOGETHER: [&str; 3] = ["ai_provider", "ollama_url", "ollama_model"];

fn set_one(db: &Database, key: &str, value: &str) -> AppResult<()> {
    if CHOSEN_TOGETHER.contains(&key) {
        return Err(AppError::Validation(format!("{key} can only be saved together with the whole choice of the provider")));
    }
    settings::set(&db.conn.lock().expect("db lock poisoned"), key, value)
}

/// Store the whole choice or nothing of it. Then everything that still runs with another one is stopped.
/// The database stays locked until then, so nothing starts in between.
///
/// Not for other commands: with another `Choice` than the app's one, nothing would be stopped.
fn save_choice(db: &Database, new: &ProviderChoice, choice: &Choice) -> AppResult<()> {
    if !["ollama", "claude", "openai"].contains(&new.provider.as_str()) {
        return Err(AppError::Validation(format!("Unknown AI provider: {}", new.provider)));
    }
    choice.change(|tell| {
        let conn = db.conn.lock().expect("db lock poisoned");
        // An old choice that cannot be read must not keep a new one from being stored.
        let before = recipient(&conn);
        let all = conn.unchecked_transaction()?;
        for (key, value) in CHOSEN_TOGETHER.iter().zip([&new.provider, &new.ollama_url, &new.ollama_model]) {
            settings::set(&all, key, value)?;
        }
        all.commit()?;
        if !matches!((before, recipient(&conn)), (Ok(before), Ok(now)) if before == now) {
            tell();
        }
        Ok(())
    })
}

/// For tests elsewhere, with a `Choice` of their own.
#[cfg(test)]
pub(crate) fn save_choice_in_a_test(db: &Database, new: &ProviderChoice, choice: &Choice) -> AppResult<()> {
    save_choice(db, new, choice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{create_provider, ContractType};
    use crate::testsupport::mock_ollama::MockOllama;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn choice_of(provider: &str, ollama_url: &str, ollama_model: &str) -> ProviderChoice {
        ProviderChoice { provider: provider.into(), ollama_url: ollama_url.into(), ollama_model: ollama_model.into() }
    }

    /// Save, and say whether that stopped what was running.
    fn stops(db: &Database, new: &ProviderChoice) -> AppResult<bool> {
        let choice = Choice::default();
        let news = choice.subscribe();
        save_choice(db, new, &choice)?;
        Ok(news.has_changed().unwrap())
    }

    const HERE: &str = "http://localhost:11434";

    #[test]
    fn only_a_change_of_who_gets_the_contract_stops_what_runs() {
        let db = Database::in_memory().unwrap();
        for (new, stopped) in [
            // The same as before, when nothing was stored.
            (choice_of("ollama", HERE, "llama3"), false),
            (choice_of("ollama", HERE, "x:cloud"), true),
            (choice_of("ollama", HERE, "x:cloud"), false),
            (choice_of("ollama", "http://192.168.1.20:11434", "x:cloud"), true),
            (choice_of("claude", "http://192.168.1.20:11434", "x:cloud"), true),
            // Ollama is not in use.
            (choice_of("claude", HERE, "llama3"), false),
        ] {
            assert_eq!(stops(&db, &new).unwrap(), stopped, "{new:?}");
            assert_eq!(stored_choice(&db.conn.lock().unwrap()).unwrap(), new);
        }
        assert!(stops(&db, &choice_of("other", HERE, "llama3")).is_err());
    }

    #[test]
    fn the_parts_of_the_choice_cannot_be_written_one_by_one() {
        let db = Database::in_memory().unwrap();
        for key in CHOSEN_TOGETHER {
            assert!(set_one(&db, key, "claude").unwrap_err().to_string().contains("together"), "{key}");
            assert_eq!(settings::get(&db.conn.lock().unwrap(), key).unwrap(), None);
        }
        set_one(&db, "claude_api_key", "made up").unwrap();
        assert_eq!(settings::get(&db.conn.lock().unwrap(), "claude_api_key").unwrap().as_deref(), Some("made up"));
    }

    #[test]
    fn a_save_that_fails_halfway_stores_nothing_and_stops_nothing() {
        let db = Database::in_memory().unwrap();
        let old = choice_of("ollama", "http://192.168.1.20:11434", "llama3");
        save_choice(&db, &old, &Choice::default()).unwrap();
        let fail = "CREATE TRIGGER fail BEFORE INSERT ON settings WHEN NEW.key = 'ollama_model' BEGIN SELECT RAISE(ABORT, 'disk full'); END;";
        db.conn.lock().unwrap().execute_batch(fail).unwrap();
        let choice = Choice::default();
        let news = choice.subscribe();
        assert!(save_choice(&db, &choice_of("claude", HERE, "other"), &choice).unwrap_err().to_string().contains("disk full"));
        assert_eq!(stored_choice(&db.conn.lock().unwrap()).unwrap(), old);
        assert!(!news.has_changed().unwrap());
    }

    #[test]
    fn a_choice_that_cannot_be_read_is_repaired_by_a_new_one() {
        let db = Database::in_memory().unwrap();
        // What is stored turns into something that is no text.
        let spoil = "CREATE TRIGGER spoil AFTER INSERT ON settings BEGIN UPDATE settings SET value = x'ff' WHERE key = NEW.key; END;";
        db.conn.lock().unwrap().execute_batch(spoil).unwrap();
        let new = choice_of("ollama", HERE, "llama3");
        assert!(stops(&db, &new).unwrap(), "stored, but nobody can tell what");
        assert!(create_provider(&db).is_err());
        db.conn.lock().unwrap().execute_batch("DROP TRIGGER spoil").unwrap();
        assert!(stops(&db, &new).unwrap(), "nobody can tell what it was before");
        assert_eq!(create_provider(&db).unwrap().name(), "ollama");
        assert!(!stops(&db, &new).unwrap());
    }

    /// From Claude to Ollama on this Mac, while the address of another machine is still stored. Jobs start
    /// all the time, and none may ask that machine.
    #[test]
    fn a_job_that_starts_during_the_switch_never_reaches_an_old_address() {
        let answer = || MockOllama::start(Some(8192), Arc::new(|_| String::new()));
        let (old, new) = (answer(), answer());
        let db = Arc::new(Database::in_memory().unwrap());
        set_one(&db, "claude_api_key", "made up").unwrap();
        let start_a_job = |db: &Database| {
            let provider = create_provider(db).unwrap();
            // Claude would be asked for real.
            if provider.name() == "ollama" {
                let _ = tauri::async_runtime::block_on(provider.text_budget_bytes(&ContractType::Lease));
            }
        };
        let choice = Choice::default();
        save_choice(&db, &choice_of("claude", &old.url, "llama3"), &choice).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let jobs = {
            let (db, done) = (db.clone(), done.clone());
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    start_a_job(&db);
                }
            })
        };
        for _ in 0..100 {
            save_choice(&db, &choice_of("claude", &old.url, "llama3"), &choice).unwrap();
            std::thread::yield_now();
            save_choice(&db, &choice_of("ollama", &new.url, "llama3"), &choice).unwrap();
            std::thread::yield_now();
        }
        done.store(true, Ordering::SeqCst);
        jobs.join().unwrap();
        start_a_job(&db);
        assert!(!new.requests.lock().unwrap().is_empty());
        assert!(old.requests.lock().unwrap().is_empty(), "an address that nobody chose was asked");
    }

    /// Once the database can be locked again, running work has already been told of the new choice.
    #[test]
    fn a_save_tells_running_work_before_it_lets_go_of_the_database() {
        let db = Arc::new(Database::in_memory().unwrap());
        save_choice(&db, &choice_of("ollama", HERE, "llama3"), &Choice::default()).unwrap();
        for _ in 0..200 {
            save_choice(&db, &choice_of("ollama", HERE, "llama3"), &Choice::default()).unwrap();
            let choice = Arc::new(Choice::default());
            let news = choice.subscribe();
            let seen = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));
            let watcher = {
                let (db, seen, stop) = (db.clone(), seen.clone(), stop.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let conn = db.conn.lock().unwrap();
                        let now = stored_choice(&conn).unwrap();
                        if now.provider == "claude" && !news.has_changed().unwrap() {
                            seen.store(true, Ordering::SeqCst);
                        }
                        drop(conn);
                        // Without a pause the save could wait very long for its turn.
                        std::thread::sleep(std::time::Duration::from_micros(20));
                    }
                })
            };
            save_choice(&db, &choice_of("claude", HERE, "llama3"), &choice).unwrap();
            stop.store(true, Ordering::SeqCst);
            watcher.join().unwrap();
            assert!(!seen.load(Ordering::SeqCst), "the new choice was stored before running work was told");
            save_choice(&db, &choice_of("ollama", HERE, "llama3"), &Choice::default()).unwrap();
        }
    }
}
