//! Settings says who gets the contract now. So nothing may go on sending to the one before.

use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::{LazyLock, Mutex};
use std::task::Poll;

use async_trait::async_trait;
use rusqlite::{Connection, OpenFlags};
use tokio::sync::watch;

use super::factory::{recipient, Recipient};
use super::provider::AiProvider;
use super::types::*;
use crate::error::{AppError, AppResult};

/// Tells all that runs that somebody else was chosen.
static CHOSEN_ANEW: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::Sender::new(()));

/// Stop every analysis and report that was started before now, also one that waits for an answer.
pub fn stop_what_is_running() {
    CHOSEN_ANEW.send_replace(());
}

/// A provider that stops for good when another one is chosen. The request it waits for is dropped at
/// once, which closes its connection.
pub struct UntilChanged {
    inner: Box<dyn AiProvider>,
    news: watch::Receiver<()>,
    stored: Option<Stored>,
}

/// The choice in the database. A second running copy of the app can change it, and nothing tells
/// this one, so it is read again each time the work goes on.
struct Stored {
    settings: Mutex<Connection>,
    chosen: Recipient,
}

impl Stored {
    /// `None` for a database in memory, which no other copy can reach.
    fn of(conn: &Connection, chosen: Recipient) -> AppResult<Option<Self>> {
        let Some(path) = conn.path().filter(|path| !path.is_empty()) else { return Ok(None) };
        let settings = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        Ok(Some(Self { settings: Mutex::new(settings), chosen }))
    }

    /// A choice that cannot be read counts as another one: nobody knows who may get the contract.
    fn still_holds(&self) -> bool {
        recipient(&self.settings.lock().expect("settings lock poisoned")).is_ok_and(|now| now == self.chosen)
    }
}

impl UntilChanged {
    pub fn new(inner: Box<dyn AiProvider>, chosen: Recipient, conn: &Connection) -> AppResult<Self> {
        Ok(Self { inner, news: CHOSEN_ANEW.subscribe(), stored: Stored::of(conn, chosen)? })
    }

    async fn run<T>(&self, work: impl Future<Output = AppResult<T>> + Send) -> AppResult<T> {
        let mut news = self.news.clone();
        let (mut news, mut work) = (pin!(news.changed()), pin!(work));
        // The work goes on only from here, so no request of it starts unseen.
        poll_fn(|context| {
            let chosen_anew = news.as_mut().poll(context).is_ready();
            if !chosen_anew && self.stored.as_ref().is_none_or(Stored::still_holds) {
                return work.as_mut().poll(context);
            }
            Poll::Ready(Err(AppError::Stopped(
                "Stopped, because another AI provider, address or model was chosen in Settings, or the choice could not be read. Nothing more is sent to the one before. Start again to use the one in Settings.".to_string(),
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
    use crate::ai::{create_provider, OllamaProvider};
    use crate::db::{settings, Database};
    use crate::testsupport::mock_ollama::{read_request, MockOllama};
    use std::io::{Read, Write};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    fn until(change: &watch::Sender<()>, inner: Box<dyn AiProvider>) -> UntilChanged {
        UntilChanged { inner, news: change.subscribe(), stored: None }
    }

    /// The server takes the contract and never answers. The change ends the wait and the connection.
    #[tokio::test]
    async fn a_change_drops_the_request_that_waits_for_its_answer() {
        let change = Arc::new(watch::Sender::new(()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (closed, was_closed) = mpsc::channel();
        let chosen_anew = change.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else { continue };
                if path == "/api/generate" {
                    chosen_anew.send_replace(());
                    let _ = closed.send(matches!(stream.read(&mut [0; 1]), Ok(0) | Err(_)));
                    return;
                }
                let known = r#"{"version": "0.13.0", "model_info": {"llama.context_length": 32768}}"#;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{known}", known.len());
            }
        });
        let provider = until(&change, Box::new(OllamaProvider::new(url, "llama3".into())));
        let error = provider.extract_clauses("A lease.", &ContractType::Lease).await.unwrap_err();
        assert!(matches!(&error, AppError::Stopped(words) if words.contains("Nothing more is sent")), "{error:?}");
        let ended = tokio::task::spawn_blocking(move || was_closed.recv_timeout(Duration::from_secs(20))).await.unwrap();
        assert_eq!(ended, Ok(true), "the connection is still open");
        // It has stopped for good, and one that starts after the change works.
        assert!(provider.text_budget_bytes(&ContractType::Lease).await.is_err());
        let server = MockOllama::start(Some(32768), Arc::new(|_| r#"{"clauses": []}"#.to_string()));
        let next = until(&change, Box::new(OllamaProvider::new(server.url.clone(), "llama3".into())));
        assert!(next.extract_clauses("A lease.", &ContractType::Lease).await.is_ok());
    }

    /// Another copy of the app shares the database, but cannot tell this one.
    #[tokio::test]
    async fn a_change_in_another_running_copy_stops_this_one_before_its_next_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let (here, there) = (Database::new(&path).unwrap(), Database::new(&path).unwrap());
        let server = MockOllama::start(Some(32768), Arc::new(|_| r#"{"clauses": []}"#.to_string()));
        settings::set(&here.conn.lock().unwrap(), "ollama_url", &server.url).unwrap();
        let provider = create_provider(&here).unwrap();
        assert!(provider.extract_clauses("First part.", &ContractType::Lease).await.is_ok());
        let sent = server.requests.lock().unwrap().len();
        settings::set(&there.conn.lock().unwrap(), "ai_provider", "openai").unwrap();
        let error = provider.extract_clauses("Second part.", &ContractType::Lease).await.unwrap_err();
        assert!(matches!(error, AppError::Stopped(_)), "{error:?}");
        assert_eq!(server.requests.lock().unwrap().len(), sent);
    }
}
