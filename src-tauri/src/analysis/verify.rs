//! Checking each extracted clause's quote against the contract's own pages.

use serde::{Deserialize, Serialize};

use crate::ai::ExtractedClause;
use crate::analysis::reading::ReadPage;
use crate::quote_match::{find_quote, MatchKind, PageText};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpanOut {
    /// Page number from 1; 0 when the text has no pages.
    pub page: u32,
    /// Byte range in that page's stored text.
    pub start: usize,
    pub end: usize,
}

/// The state of one clause: "In the contract" when `confirmed`, otherwise "Not confirmed".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClauseCheck {
    pub confirmed: bool,
    /// "exact" or "fuzzy" when confirmed.
    pub match_kind: Option<String>,
    pub score: f64,
    pub spans: Vec<SpanOut>,
}

impl ClauseCheck {
    /// Pages the quote is on, in order. Empty for unpaged text.
    pub fn pages(&self) -> Vec<u32> {
        let mut p: Vec<u32> = self.spans.iter().map(|s| s.page).filter(|p| *p > 0).collect();
        p.sort_unstable();
        p.dedup();
        p
    }
}

pub fn check_clauses(pages: &[ReadPage], clauses: &[ExtractedClause]) -> Vec<ClauseCheck> {
    let texts: Vec<PageText> = pages.iter().map(|p| PageText { page: p.number, text: &p.text }).collect();
    clauses
        .iter()
        .map(|c| match find_quote(&texts, &c.text) {
            Some(m) => ClauseCheck {
                confirmed: true,
                match_kind: Some(match m.kind {
                    MatchKind::Exact => "exact".to_string(),
                    MatchKind::Fuzzy => "fuzzy".to_string(),
                }),
                score: m.score,
                spans: m.spans.into_iter().map(|s| SpanOut { page: s.page, start: s.start, end: s.end }).collect(),
            },
            None => ClauseCheck { confirmed: false, match_kind: None, score: 0.0, spans: Vec::new() },
        })
        .collect()
}

/// Clause types whose every clause is unconfirmed. These count as present, but not as evidence.
pub fn unconfirmed_types(clauses: &[ExtractedClause], checks: &[ClauseCheck]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (c, k) in clauses.iter().zip(checks) {
        if k.confirmed || out.contains(&c.clause_type) {
            continue;
        }
        let has_confirmed_sibling = clauses
            .iter()
            .zip(checks)
            .any(|(o, ok)| ok.confirmed && o.clause_type == c.clause_type);
        if !has_confirmed_sibling {
            out.push(c.clause_type.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clause(t: &str, text: &str) -> ExtractedClause {
        ExtractedClause {
            clause_type: t.into(),
            title: t.into(),
            text: text.into(),
            section_reference: None,
            importance: "medium".into(),
        }
    }

    fn pages() -> Vec<ReadPage> {
        vec![
            ReadPage { number: 1, text: "Rent is due on the first day of each month.".into() },
            ReadPage { number: 2, text: "The Tenant shall not keep animals.".into() },
        ]
    }

    #[test]
    fn real_quotes_are_confirmed_with_pages_and_fakes_are_not() {
        let clauses = vec![
            clause("rent_and_payment", "Rent is due on the first day of each month."),
            clause("use_restrictions", "The Tenant shall not keep animals."),
            clause("insurance_requirements", "The Tenant shall insure the moon."),
        ];
        let checks = check_clauses(&pages(), &clauses);
        assert!(checks[0].confirmed && checks[1].confirmed && !checks[2].confirmed);
        assert_eq!(checks[1].pages(), vec![2]);
        assert!(checks[2].pages().is_empty());
        assert_eq!(unconfirmed_types(&clauses, &checks), vec!["insurance_requirements"]);
    }

    #[test]
    fn a_type_with_one_confirmed_clause_is_not_unconfirmed() {
        let clauses = vec![
            clause("use_restrictions", "The Tenant shall not keep animals."),
            clause("use_restrictions", "Invented sentence about parking."),
        ];
        let checks = check_clauses(&pages(), &clauses);
        assert!(unconfirmed_types(&clauses, &checks).is_empty());
    }
}
