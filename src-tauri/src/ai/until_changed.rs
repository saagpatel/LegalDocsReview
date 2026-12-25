//! Settings says who gets the contract now. So nothing may go on sending to the one before.

use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::Poll;

use async_trait::async_trait;

use super::provider::AiProvider;
use super::types::*;
use crate::error::{AppError, AppResult};

/// Counts how often somebody else was chosen.
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Stop every analysis and report that was started before now.
pub fn stop_what_is_running() {
    CHANGES.fetch_add(1, Ordering::SeqCst);
}

/// A provider that stops for good when another one is chosen. It looks each time its work goes on,
/// so also between the requests of one call, and gives up a request that waits for its answer as
/// soon as something arrives.
pub struct UntilChanged {
    inner: Box<dyn AiProvider>,
    changes: &'static AtomicU64,
    before: u64,
}

impl UntilChanged {
    pub fn new(inner: Box<dyn AiProvider>) -> Self {
        Self::counting(inner, &CHANGES)
    }

    fn counting(inner: Box<dyn AiProvider>, changes: &'static AtomicU64) -> Self {
        Self { inner, changes, before: changes.load(Ordering::SeqCst) }
    }

    async fn run<T>(&self, work: impl Future<Output = AppResult<T>> + Send) -> AppResult<T> {
        let mut work = pin!(work);
        poll_fn(|context| {
            if self.changes.load(Ordering::SeqCst) == self.before {
                return work.as_mut().poll(context);
            }
            Poll::Ready(Err(AppError::AiProvider(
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
    use crate::testsupport::mock_ollama::MockOllama;
    use std::sync::Arc;

    /// The first answer of the model comes while somebody chooses another provider.
    #[tokio::test]
    async fn after_a_change_nothing_more_is_sent_to_the_one_before() {
        static HERE: AtomicU64 = AtomicU64::new(0);
        let server = MockOllama::start(
            Some(32768),
            Arc::new(|prompt| {
                if prompt.contains("Second window.") {
                    HERE.fetch_add(1, Ordering::SeqCst);
                }
                r#"{"parties": [], "clauses": []}"#.to_string()
            }),
        );
        let ollama = || Box::new(OllamaProvider::new(server.url.clone(), "llama3".into()));
        let provider = UntilChanged::counting(ollama(), &HERE);
        let ask = |text: &'static str| provider.extract_clauses(text, &ContractType::Lease);
        assert!(ask("First window.").await.is_ok());
        assert!(ask("Second window.").await.unwrap_err().to_string().contains("Nothing more is sent"));
        let sent = server.requests.lock().unwrap().len();
        assert!(ask("Third window.").await.is_err());
        assert_eq!(server.requests.lock().unwrap().len(), sent);
        // One that starts after the change works.
        assert!(UntilChanged::counting(ollama(), &HERE).extract_clauses("Again.", &ContractType::Lease).await.is_ok());
    }

    /// The change comes between two requests of one call: before the contract, nothing was sent yet.
    #[tokio::test]
    async fn a_change_between_two_requests_of_one_call_stops_the_second() {
        static HERE: AtomicU64 = AtomicU64::new(0);
        struct TwoRequests(Arc<AtomicU64>);
        #[async_trait]
        impl AiProvider for TwoRequests {
            fn name(&self) -> &str { "two" }
            async fn extract_clauses(&self, _: &str, _: &ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
            async fn score_risk(&self, _: &ExtractionResponse, _: &ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
            async fn generate_summary(&self, _: &ExtractionResponse, _: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
            async fn text_budget_bytes(&self, _: &ContractType) -> AppResult<Option<usize>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                HERE.fetch_add(1, Ordering::SeqCst);
                let mut waited = false;
                poll_fn(|context| {
                    context.waker().wake_by_ref();
                    if std::mem::replace(&mut waited, true) { Poll::Ready(()) } else { Poll::Pending }
                })
                .await;
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(None)
            }
        }
        let sent = Arc::new(AtomicU64::new(0));
        let provider = UntilChanged::counting(Box::new(TwoRequests(sent.clone())), &HERE);
        assert!(provider.text_budget_bytes(&ContractType::Lease).await.is_err());
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    }
}
