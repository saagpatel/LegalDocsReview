//! Checking the quote of every extracted clause against the contract's own pages.

use crate::ai::{ExtractedClause, ExtractionResponse};
use crate::analysis::reading::ReadPage;
use crate::quote_match::{Contract, PageText, Span};

/// One clause: its quote stands in the contract word for word, or it is not confirmed. This says
/// nothing about whether the clause is of the type the model gave it.
pub struct ClauseCheck {
    pub confirmed: bool,
    pub spans: Vec<Span>,
}

impl ClauseCheck {
    /// Pages the quote is on, in order. Empty for text without pages.
    pub fn pages(&self) -> Vec<i32> {
        self.spans.iter().filter(|s| s.page > 0).map(|s| s.page as i32).collect()
    }
}

pub fn check_clauses(pages: &[ReadPage], clauses: &[ExtractedClause]) -> Vec<ClauseCheck> {
    let contract = Contract::new(pages.iter().map(|p| PageText { page: p.number, text: &p.text }).collect());
    clauses
        .iter()
        .map(|c| {
            let spans = contract.find(&c.text);
            ClauseCheck { confirmed: spans.is_some(), spans: spans.unwrap_or_default() }
        })
        .collect()
}

/// The extraction as scoring and the summary may see it: confirmed clauses only, with the types
/// that have no confirmed clause named as present but unconfirmed.
pub fn confirmed_only(extraction: &ExtractionResponse, checks: &[ClauseCheck]) -> ExtractionResponse {
    let mut seen = extraction.clone();
    let mut keep = checks.iter().map(|k| k.confirmed);
    seen.clauses.retain(|_| keep.next().unwrap_or(false));
    seen.unconfirmed_types.clear();
    for c in &extraction.clauses {
        let known = seen.clauses.iter().any(|o| o.clause_type == c.clause_type) || seen.unconfirmed_types.contains(&c.clause_type);
        if !known {
            seen.unconfirmed_types.push(c.clause_type.clone());
        }
    }
    seen
}
