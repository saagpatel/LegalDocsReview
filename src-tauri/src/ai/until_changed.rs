//! Settings says who gets the contract now. So nothing may go on sending to the one before.

use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::task::Poll;

use async_trait::async_trait;
use tokio::sync::watch;

use super::provider::AiProvider;
use super::types::*;
use crate::error::{AppError, AppResult};

/// The choice in Settings of who gets the contract, for all that runs in this app.
pub static CHOICE: LazyLock<Arc<Choice>> = LazyLock::new(Default::default);

/// Work goes on, and the choice changes, only one after the other. So work that has seen the old choice
/// has handed over its request before the change is made, and nothing starts after it.
///
/// Lock order: `turn`, then the database. Work never takes the database while it has its turn, and no
/// turn lasts longer than one poll, so a save waits for no answer.
#[derive(Default)]
pub struct Choice {
    turn: Mutex<()>,
    news: watch::Sender<()>,
}

impl Choice {
    /// A panic in some work does not harm the choice.
    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run `save`, which stores a choice. It calls what it is given when somebody else was chosen: that
    /// stops every analysis and report that was started before, also one that waits for an answer.
    pub fn change<T>(&self, save: impl FnOnce(&dyn Fn()) -> T) -> T {
        let _turn = self.turn();
        save(&|| {
            self.news.send_replace(());
        })
    }

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.news.subscribe()
    }
}

/// A provider that stops for good when another one is chosen. The request it waits for is dropped at
/// once, which closes its connection.
pub struct UntilChanged {
    inner: Box<dyn AiProvider>,
    choice: Arc<Choice>,
    /// Never marked as seen, so it goes on telling of a change.
    news: watch::Receiver<()>,
}

impl UntilChanged {
    pub fn new(inner: Box<dyn AiProvider>, choice: Arc<Choice>) -> Self {
        let news = choice.subscribe();
        Self { inner, choice, news }
    }

    async fn run<T>(&self, work: impl Future<Output = AppResult<T>> + Send) -> AppResult<T> {
        let mut news = self.news.clone();
        let (mut wake, mut work) = (pin!(news.changed()), pin!(work));
        // The work goes on only from here, so no request of it starts unseen.
        poll_fn(|context| {
            let _turn = self.choice.turn();
            // This only asks to be woken. Whether there was a change is looked up below.
            let woken = wake.as_mut().poll(context).is_ready();
            if !woken && matches!(self.news.has_changed(), Ok(false)) {
                return work.as_mut().poll(context);
            }
            Poll::Ready(Err(AppError::Stopped(
                "Stopped, because another AI provider, address or model was chosen in Settings. Nothing more is sent to the one before. Start again to use the new one.".to_string(),
            )))
        })
        .await
    }
}

#[async_trait]
impl AiProvider for UntilChanged {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn text_budget_bytes(&self, contract_type: &ContractType) -> AppResult<Option<usize>> {
        self.run(self.inner.text_budget_bytes(contract_type)).await
    }

    async fn extract_clauses(&self, text: &str, contract_type: &ContractType) -> AppResult<ExtractionResponse> {
        self.run(self.inner.extract_clauses(text, contract_type)).await
    }

    async fn score_risk(&self, extraction: &ExtractionResponse, contract_type: &ContractType) -> AppResult<RiskAssessmentResponse> {
        self.run(self.inner.score_risk(extraction, contract_type)).await
    }

    async fn generate_summary(&self, extraction: &ExtractionResponse, risk: &RiskAssessmentResponse) -> AppResult<String> {
        self.run(self.inner.generate_summary(extraction, risk)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::OllamaProvider;
    use crate::testsupport::mock_ollama::{read_request, MockOllama};
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    fn choose_another(choice: &Choice) {
        choice.change(|tell| tell());
    }

    /// An Ollama that calls `at` with each request before it answers, up to the one where `at` says stop.
    /// Gives the address, and at the end the paths that were asked for.
    fn ollama(mut at: impl FnMut(&str, &mut TcpStream) -> bool + Send + 'static) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else { break };
                let go_on = at(&path, &mut stream);
                asked.push(path);
                if !go_on {
                    break;
                }
                let known = r#"{"version": "0.13.0", "model_info": {"llama.context_length": 32768}}"#;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{known}", known.len());
            }
            asked
        });
        (url, server)
    }

    fn is_stopped<T: std::fmt::Debug>(answer: AppResult<T>) -> bool {
        matches!(answer, Err(AppError::Stopped(words)) if words.contains("Nothing more is sent"))
    }

    /// The server takes the contract and never answers. The change ends the wait and the connection.
    #[tokio::test]
    async fn a_change_drops_the_request_that_waits_for_its_answer() {
        let choice = Arc::new(Choice::default());
        let (closed, was_closed) = mpsc::channel();
        let settings = choice.clone();
        let (url, server) = ollama(move |path, stream| {
            if path != "/api/generate" {
                return true;
            }
            stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            choose_another(&settings);
            let _ = closed.send(matches!(stream.read(&mut [0; 1]), Ok(0)));
            false
        });
        let provider = UntilChanged::new(Box::new(OllamaProvider::new(url, "llama3".into())), choice.clone());
        assert!(is_stopped(provider.extract_clauses("A lease.", &ContractType::Lease).await));
        let ended = tokio::task::spawn_blocking(move || was_closed.recv()).await.unwrap();
        assert_eq!(ended, Ok(true), "the connection is still open");
        server.join().unwrap();
        // It has stopped for good, and one that starts after the change works.
        assert!(is_stopped(provider.text_budget_bytes(&ContractType::Lease).await));
        let read: ExtractionResponse = serde_json::from_value(serde_json::json!({
            "parties": [], "effective_date": null, "termination_date": null, "clauses": [], "contract_type": "lease", "raw_json": "",
        }))
        .unwrap();
        let scored = RiskAssessmentResponse { overall_score: 1, risk_level: "low".into(), flags: vec![], summary: String::new() };
        assert!(is_stopped(provider.score_risk(&read, &ContractType::Lease).await));
        assert!(is_stopped(provider.generate_summary(&read, &scored).await));
        let next = MockOllama::start(Some(32768), Arc::new(|_| r#"{"clauses": []}"#.to_string()));
        let provider = UntilChanged::new(Box::new(OllamaProvider::new(next.url.clone(), "llama3".into())), choice);
        assert!(provider.extract_clauses("A lease.", &ContractType::Lease).await.is_ok());
    }

    /// The change is made when only the questions before the contract were sent.
    #[tokio::test]
    async fn a_change_before_the_contract_is_sent_keeps_it_here() {
        let choice = Arc::new(Choice::default());
        let settings = choice.clone();
        let (url, server) = ollama(move |path, _| {
            if path == "/api/show" {
                choose_another(&settings);
            }
            true
        });
        let provider = UntilChanged::new(Box::new(OllamaProvider::new(url.clone(), "llama3".into())), choice);
        assert!(is_stopped(provider.extract_clauses("A lease.", &ContractType::Lease).await));
        // An empty connection ends the server.
        drop(TcpStream::connect(url.trim_start_matches("http://")).unwrap());
        assert_eq!(server.join().unwrap(), ["/api/version", "/api/show"]);
    }

    /// Hands its contract over in the middle of a poll, after somebody has started to save another choice.
    struct SlowToSend {
        choice: Arc<Choice>,
        saved: Arc<AtomicBool>,
        sent_after_the_save: Arc<AtomicBool>,
        polls: Arc<Mutex<u32>>,
    }

    #[async_trait]
    impl AiProvider for SlowToSend {
        fn name(&self) -> &str { "slow" }
        async fn extract_clauses(&self, _: &str, _: &ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
        async fn score_risk(&self, _: &ExtractionResponse, _: &ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
        async fn generate_summary(&self, _: &ExtractionResponse, _: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
        async fn text_budget_bytes(&self, _: &ContractType) -> AppResult<Option<usize>> {
            poll_fn(|_| {
                *self.polls.lock().unwrap() += 1;
                let (choice, saved) = (self.choice.clone(), self.saved.clone());
                let (done, is_done) = mpsc::channel();
                std::thread::spawn(move || {
                    choice.change(|tell| {
                        saved.store(true, Ordering::SeqCst);
                        tell();
                    });
                    let _ = done.send(());
                });
                // Time enough for a save that does not wait for its turn.
                let _ = is_done.recv_timeout(Duration::from_millis(300));
                self.sent_after_the_save.store(self.saved.load(Ordering::SeqCst), Ordering::SeqCst);
                Poll::Pending
            })
            .await
        }
    }

    /// Between the look at the choice and the sending no save can finish. The save then goes through while
    /// the request still waits, so neither waits for the other for good.
    #[tokio::test]
    async fn a_save_cannot_finish_between_the_check_and_the_sending() {
        let choice = Arc::new(Choice::default());
        let (saved, sent_after_the_save, polls) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(0)));
        let slow = SlowToSend { choice: choice.clone(), saved: saved.clone(), sent_after_the_save: sent_after_the_save.clone(), polls: polls.clone() };
        let provider = UntilChanged::new(Box::new(slow), choice);
        assert!(is_stopped(provider.text_budget_bytes(&ContractType::Lease).await));
        assert!(saved.load(Ordering::SeqCst) && !sent_after_the_save.load(Ordering::SeqCst), "sent to the old one after the save");
        assert_eq!(*polls.lock().unwrap(), 1);
    }

    /// Holds the turn, then asks for the database. A save that took the database first would wait
    /// for this turn while this work waits for the database.
    struct HoldsThenDb {
        db: Arc<crate::db::Database>,
        started: Mutex<Option<mpsc::Sender<()>>>,
    }

    #[async_trait]
    impl AiProvider for HoldsThenDb {
        fn name(&self) -> &str { "holds" }
        async fn extract_clauses(&self, _: &str, _: &ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
        async fn score_risk(&self, _: &ExtractionResponse, _: &ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
        async fn generate_summary(&self, _: &ExtractionResponse, _: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
        async fn text_budget_bytes(&self, _: &ContractType) -> AppResult<Option<usize>> {
            poll_fn(|_| {
                if let Some(started) = self.started.lock().unwrap().take() {
                    let _ = started.send(());
                    // Hold the turn long enough for a save to start and, if it takes the database first, to hold it.
                    std::thread::sleep(Duration::from_millis(300));
                }
                let _conn = self.db.conn.lock().unwrap();
                Poll::Ready(Ok(Some(1000)))
            })
            .await
        }
    }

    /// The save takes the turn before the database. Work under UntilChanged on the same Choice can
    /// finish at the same time; a deadlock fails the wait.
    #[test]
    fn a_save_takes_the_turn_before_the_database() {
        use crate::ai::ProviderChoice;
        use crate::commands::settings_commands::save_choice_in_a_test;
        use crate::db::Database;
        let db = Arc::new(Database::in_memory().unwrap());
        let choice = Arc::new(Choice::default());
        let here = ProviderChoice { provider: "ollama".into(), ollama_url: "http://localhost:11434".into(), ollama_model: "llama3".into() };
        save_choice_in_a_test(&db, &here, &choice).unwrap();
        let (started, is_started) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let holds = HoldsThenDb { db: db.clone(), started: Mutex::new(Some(started)) };
        let provider = UntilChanged::new(Box::new(holds), choice.clone());
        let work_done = done.clone();
        std::thread::spawn(move || {
            let _ = tauri::async_runtime::block_on(provider.text_budget_bytes(&ContractType::Lease));
            let _ = work_done.send("work");
        });
        is_started.recv_timeout(Duration::from_secs(1)).unwrap();
        std::thread::spawn(move || {
            let next = ProviderChoice { provider: "claude".into(), ollama_url: here.ollama_url, ollama_model: here.ollama_model };
            save_choice_in_a_test(&db, &next, &choice).unwrap();
            let _ = done.send("save");
        });
        let mut ended = [finished.recv_timeout(Duration::from_secs(2)).ok(), finished.recv_timeout(Duration::from_secs(2)).ok()];
        ended.sort();
        assert_eq!(ended, [Some("save"), Some("work")], "a save and running work waited for each other");
    }
}
