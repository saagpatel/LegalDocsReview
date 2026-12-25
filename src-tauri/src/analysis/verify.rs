//! Checking the quote of every extracted clause against the contract's own pages.

use serde::Serialize;

use crate::ai::{ExtractedClause, ExtractionResponse};
use crate::analysis::reading::ReadPage;
use crate::quote_match::{Contract, Lookup, PageText};

pub fn is_confirmed(check: &Lookup) -> bool {
    matches!(check, Lookup::Found(_))
}

/// A byte range in the stored text of one page. Page 0: text without pages.
#[derive(Serialize)]
pub struct QuoteSpan {
    pub page: u32,
    pub start: usize,
    pub end: usize,
}

/// What is said about words whose tick mark is another one in the contract. It holds for a mark that
/// says "chosen", for one that says "not chosen" and for one that only the quote has.
pub const OTHER_MARK: &str = "stand in the contract, but a mark beside them (such as ○, ☐, ☒ or ✓) is not the same in the quote. It may say whether they hold. Look there.";

/// A lookup as the screen gets it. `state` is "found", "other_mark", "too_short" or "missing".
#[derive(Serialize)]
pub struct ShownCheck {
    pub state: &'static str,
    pub spans: Vec<QuoteSpan>,
    pub several: bool,
    pub before: Option<String>,
    pub after: Option<String>,
    pub skipped: Vec<String>,
}

impl From<Lookup> for ShownCheck {
    fn from(check: Lookup) -> Self {
        let nowhere = |state| ShownCheck { state, spans: vec![], several: false, before: None, after: None, skipped: vec![] };
        let (state, place) = match check {
            Lookup::TooShort => return nowhere("too_short"),
            Lookup::Missing => return nowhere("missing"),
            Lookup::OtherMark(place) => ("other_mark", place),
            Lookup::Found(place) => ("found", place),
        };
        ShownCheck {
            state,
            spans: place.spans.iter().map(|s| QuoteSpan { page: s.page, start: s.start, end: s.end }).collect(),
            several: place.several,
            before: place.before,
            after: place.after,
            skipped: place.skipped,
        }
    }
}

/// One answer per clause, in the same order. It is about words only: a true sentence under the
/// wrong clause type is found.
pub fn check_clauses(pages: &[ReadPage], clauses: &[ExtractedClause]) -> Vec<Lookup> {
    let contract = Contract::new(pages.iter().map(|p| PageText { page: p.number, text: &p.text }).collect());
    clauses.iter().map(|c| contract.find(&c.text)).collect()
}

/// The extraction as a model may see it: confirmed clauses only, with the types that have no
/// confirmed clause named as present but unconfirmed.
pub fn confirmed_only(extraction: &ExtractionResponse, checks: &[Lookup]) -> ExtractionResponse {
    let mut seen = extraction.clone();
    let mut keep = checks.iter().map(is_confirmed);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_counts_as_unconfirmed_only_when_none_of_its_clauses_is_confirmed() {
        let clause = |kind: &str, text: &str| ExtractedClause { clause_type: kind.into(), title: kind.into(), text: text.into(), section_reference: None, importance: "low".into() };
        let extraction = ExtractionResponse {
            parties: vec![],
            effective_date: None,
            termination_date: None,
            clauses: vec![
                clause("use", "The Tenant shall whistle."),
                clause("law", "The law of the moon governs."),
                clause("use", "No pets are allowed."),
                clause("law", "The law of Mars governs."),
                clause("term", "Net 30"),
            ],
            contract_type: "lease".into(),
            raw_json: String::new(),
            coverage: None,
            unconfirmed_types: vec!["left over".into()],
        };
        let checks = check_clauses(&[ReadPage { number: 1, text: "No pets are allowed. Net 30.".into() }], &extraction.clauses);
        assert_eq!(checks.iter().map(is_confirmed).collect::<Vec<_>>(), vec![false, false, true, false, false]);
        assert_eq!(checks[4], Lookup::TooShort);
        let seen = confirmed_only(&extraction, &checks);
        assert_eq!(seen.clauses.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["No pets are allowed."]);
        assert_eq!(seen.unconfirmed_types, vec!["law", "term"]);
    }
}
