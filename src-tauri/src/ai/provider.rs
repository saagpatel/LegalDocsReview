use async_trait::async_trait;

use crate::error::AppResult;
use super::types::*;

#[async_trait]
pub trait AiProvider: Send + Sync {
    fn name(&self) -> &str;

    /// How many bytes of contract text one extraction call can carry. `None` means no practical
    /// limit, so the whole contract goes in one call.
    async fn text_budget_bytes(&self, _contract_type: &ContractType) -> AppResult<Option<usize>> {
        Ok(None)
    }

    /// How many bytes of clauses one risk call can carry. `None` means no practical limit.
    async fn risk_budget_bytes(&self) -> AppResult<Option<usize>> {
        Ok(None)
    }

    /// Extract clauses from one window of text.
    async fn extract_clauses(
        &self,
        text: &str,
        contract_type: &ContractType,
    ) -> AppResult<ExtractionResponse>;

    async fn score_risk(
        &self,
        extraction: &ExtractionResponse,
        contract_type: &ContractType,
    ) -> AppResult<RiskAssessmentResponse>;

    async fn compare_documents(
        &self,
        text_a: &str,
        text_b: &str,
        contract_type: &ContractType,
    ) -> AppResult<ComparisonResponse>;

    /// Explain one changed passage in a sentence or two. The change itself was found without a model.
    async fn explain_change(
        &self,
        passage_a: &str,
        passage_b: &str,
        changed_a: &str,
        changed_b: &str,
        contract_type: &ContractType,
    ) -> AppResult<String>;

    async fn generate_summary(
        &self,
        extraction: &ExtractionResponse,
        risk: &RiskAssessmentResponse,
    ) -> AppResult<String>;
}
