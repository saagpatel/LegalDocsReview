//! Reading a contract in windows of whole pages, and saying how much was read.
//!
//! A window is a run of whole pages that fits the model's text budget. A window of two or more
//! pages shares its last page with the next window. Where a window held a single page there is no
//! shared page, so the next window starts with the tail of the page before it. If even that is
//! impossible the edge is recorded in the coverage. There are at most [`MAX_WINDOWS`] windows, and
//! the answers are merged. A window counts as read when it came back as valid JSON with at least one
//! clause. Coverage is the union of the pages of those windows, and every edge between two read pages
//! that none of them saw is recorded.

use std::sync::Arc;

use crate::ai::{page_ranges, AiProvider, ContractType, Coverage, ExtractedClause, ExtractionResponse};
use crate::error::{AppError, AppResult};
use crate::quote_match::{Contract, Lookup, PageText};

pub const MAX_WINDOWS: usize = 12;

/// Bytes of the previous page carried into a window that shares no page with the one before it.
pub const TAIL_BYTES: usize = 1200;

/// A tail shorter than this (unless it is the whole page) is not worth carrying.
const MIN_TAIL: usize = 200;

/// A page with fewer letters than this is marked as holding very little text.
pub const THIN_LETTERS: usize = 40;

/// One page of the contract. `number` 0 means an unpaged text.
#[derive(Debug, Clone)]
pub struct ReadPage {
    pub number: u32,
    pub text: String,
}

/// Inclusive page index range into the page list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub first: usize,
    pub last: usize,
}

fn marker(page: &ReadPage) -> String {
    if page.number == 0 {
        String::new()
    } else {
        format!("[Page {}]\n", page.number)
    }
}

fn cost(page: &ReadPage) -> usize {
    marker(page).len() + page.text.len() + 1
}

/// Greedy windows of whole pages, one page of overlap, at most `max_windows`.
/// A page bigger than the budget gets a window of its own; the model will refuse it and the page
/// stays unread.
pub fn plan_windows(pages: &[ReadPage], budget_bytes: Option<usize>, max_windows: usize) -> Vec<Window> {
    if pages.is_empty() || max_windows == 0 {
        return Vec::new();
    }
    let Some(budget) = budget_bytes else {
        return vec![Window { first: 0, last: pages.len() - 1 }];
    };
    let mut windows = Vec::new();
    let mut start = 0;
    while start < pages.len() && windows.len() < max_windows {
        let mut last = start;
        let mut used = cost(&pages[start]);
        while last + 1 < pages.len() && used + cost(&pages[last + 1]) <= budget {
            last += 1;
            used += cost(&pages[last]);
        }
        windows.push(Window { first: start, last });
        if last + 1 >= pages.len() {
            break;
        }
        // One page of overlap, but always move forward.
        start = if last > start { last } else { last + 1 };
    }
    windows
}

/// True when `line` starts a clause and the line before it ended a sentence. A PDF breaks every
/// visual line, so a wrapped line must not pass: only a top-level number followed by a capital
/// letter ("8. Rent"), or "Section 8" followed by a stop, a colon or a short capitalised heading.
/// Sub-numbers ("7.4 The ..."), decimals ("1.5 times ..."), "30. days after ..." and "Section 12
/// shall ..." are lines inside a clause. When in doubt the answer is no.
fn starts_a_clause(previous_line: &str, line: &str) -> bool {
    if !previous_line.trim_end().ends_with(['.', '!', '?']) {
        return false;
    }
    let l = line.trim_start();
    let digits = l.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &l[digits..];
        // "8. Rent": a stop, a space, a capital letter. Not "7.4" and not "30. days".
        return rest
            .strip_prefix('.')
            .and_then(|r| r.strip_prefix(' '))
            .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_uppercase()));
    }
    let Some(after) = l.strip_prefix("Section ") else { return false };
    let n = after.chars().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return false;
    }
    let rest = &after[n..];
    rest.starts_with(['.', ':'])
        || (rest.starts_with(' ')
            && rest.trim().len() <= 60
            && rest.trim_start().starts_with(|c: char| c.is_uppercase()))
}

/// The end of a page, at most `max` bytes. The flag says whether the tail starts where a clause
/// starts (the whole page, or a top-level section after a finished sentence), so a clause that
/// begins on this page is carried whole. A tail that starts anywhere else cannot promise that.
fn tail_of(page: &ReadPage, max: usize) -> (String, bool) {
    let t = page.text.trim_end();
    if t.len() <= max {
        return (t.to_string(), true);
    }
    let mut start = t.len() - max;
    while !t.is_char_boundary(start) {
        start += 1;
    }
    for (i, _) in t.match_indices('\n') {
        if i + 1 < start {
            continue;
        }
        let previous_line = t[..i].rsplit('\n').next().unwrap_or("");
        let rest = &t[i + 1..];
        if starts_a_clause(previous_line, rest.lines().next().unwrap_or("")) {
            return (rest.to_string(), true);
        }
    }
    let cut = &t[start..];
    let snapped = match cut.find(char::is_whitespace) {
        Some(i) => cut[i..].trim_start(),
        None => cut,
    };
    (snapped.to_string(), false)
}

/// The text of a window that shares no page with the one before it: the tail of the page before
/// it (as much as the budget has room for, at most `TAIL_BYTES`) followed by the window. `budget`
/// of `None` carries no tail. The flag says whether a clause over the page edge is seen whole.
pub fn window_with_tail(pages: &[ReadPage], w: Window, budget: Option<usize>) -> (String, bool) {
    let body = window_text(pages, w);
    if w.first == 0 {
        return (body, true);
    }
    let Some(budget) = budget else { return (body, false) };
    let prev = &pages[w.first - 1];
    let header = format!("[End of page {}, repeated for context; its start was read in the window before]\n", prev.number);
    let free = budget.saturating_sub(body.len() + header.len() + 1);
    let wanted = prev.text.trim_end().len().min(MIN_TAIL);
    if free < wanted {
        return (body, false);
    }
    let (tail, boundary) = tail_of(prev, free.min(TAIL_BYTES));
    (format!("{header}{tail}\n{body}"), boundary)
}

pub fn window_text(pages: &[ReadPage], w: Window) -> String {
    pages[w.first..=w.last]
        .iter()
        .map(|p| format!("{}{}\n", marker(p), p.text))
        .collect()
}

fn same_clause(a: &ExtractedClause, b: &ExtractedClause) -> bool {
    if a.clause_type != b.clause_type {
        return false;
    }
    let fold = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let (x, y) = (fold(&a.text), fold(&b.text));
    x == y || x.contains(&y) || y.contains(&x)
}

/// Merge window answers: the same clause seen in two overlapping windows is kept once. A quote that
/// stands in the contract wins over one with another tick mark beside it, and that one over all others.
/// Only between equals does the longer one win.
pub fn merge(parts: Vec<ExtractionResponse>, contract_type: &ContractType, pages: &[ReadPage]) -> ExtractionResponse {
    let contract = Contract::new(pages.iter().map(|p| PageText { page: p.number, text: &p.text }).collect());
    let worth = |c: &ExtractedClause| {
        let rank = match contract.find(&c.text) {
            Lookup::Found(_) => 2,
            Lookup::OtherMark(_) => 1,
            Lookup::Missing | Lookup::TooShort => 0,
        };
        (rank, c.text.len())
    };
    let mut date_notes: Vec<String> = Vec::new();
    let mut merged = ExtractionResponse {
        parties: Vec::new(),
        effective_date: None,
        termination_date: None,
        clauses: Vec::new(),
        contract_type: contract_type_name(contract_type),
        raw_json: String::new(),
        coverage: None,
        unconfirmed_types: Vec::new(),
    };
    for part in parts {
        for p in part.parties {
            if !merged.parties.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                merged.parties.push(p);
            }
        }
        merged.effective_date = keep_first_date(merged.effective_date.take(), part.effective_date, "effective", &mut date_notes);
        merged.termination_date = keep_first_date(merged.termination_date.take(), part.termination_date, "termination", &mut date_notes);
        for c in part.clauses {
            match merged.clauses.iter_mut().find(|m| same_clause(m, &c)) {
                Some(existing) => {
                    if worth(&c) > worth(existing) {
                        *existing = c;
                    }
                }
                None => merged.clauses.push(c),
            }
        }
    }
    merged.coverage = Some(Coverage { notes: date_notes, ..Coverage::default() });
    merged
}

/// The first date found stays, and a different later one is said out loud instead of dropped.
fn keep_first_date(current: Option<String>, later: Option<String>, what: &str, notes: &mut Vec<String>) -> Option<String> {
    match (current, later) {
        (Some(a), Some(b)) if a.trim() != b.trim() => {
            let note = format!("The {what} date differs between parts of the contract ({a} and {b}); {a} is shown");
            if !notes.contains(&note) {
                notes.push(note);
            }
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

fn contract_type_name(ct: &ContractType) -> String {
    match ct {
        ContractType::Nda => "nda",
        ContractType::ServiceAgreement => "service_agreement",
        ContractType::Lease => "lease",
    }
    .to_string()
}

/// Read the whole contract through the provider, window by window.
/// Fails only if no window returned a clause.
pub async fn read_contract(
    provider: &Arc<dyn AiProvider>,
    pages: &[ReadPage],
    contract_type: &ContractType,
    max_windows: usize,
) -> AppResult<ExtractionResponse> {
    if pages.is_empty() {
        return Err(AppError::Validation("Document text not yet extracted".to_string()));
    }
    let paged = pages.iter().all(|p| p.number != 0);
    // A page with no letters (a scan inside a normal PDF) is never sent and never counted as read.
    let (with_text, blank): (Vec<ReadPage>, Vec<ReadPage>) =
        pages.iter().cloned().partition(|p| !paged || p.text.chars().any(|c| c.is_alphabetic()));
    let empty_pages: Vec<i32> = blank.iter().map(|p| p.number as i32).collect();
    if with_text.is_empty() {
        return Err(AppError::Validation("No page has any text. The PDF may be a scan.".to_string()));
    }
    let all_pages = pages;
    let thin_pages: Vec<i32> = if paged {
        with_text
            .iter()
            .filter(|p| p.text.chars().filter(|c| c.is_alphabetic()).count() < THIN_LETTERS)
            .map(|p| p.number as i32)
            .collect()
    } else {
        Vec::new()
    };
    let pages = &with_text[..];
    let budget = provider.text_budget_bytes(contract_type).await?;
    // A tail only rides along in a window that shares no page with the one before it, and is cut
    // to the room that window leaves. The plan uses the full budget, so tails never cost a page.
    let tail_ok = budget.is_some_and(|b| b >= 4 * TAIL_BYTES);
    let tail_budget = budget.filter(|_| tail_ok);
    let windows = plan_windows(pages, budget, max_windows);
    let mut parts = Vec::new();
    // Windows whose answer names a clause. An answer without any does not show that the text was read.
    let mut good: Vec<bool> = Vec::new();
    // Whether the window carries a tail of the page before it that starts where a clause starts.
    let mut carries_edge: Vec<bool> = Vec::new();
    let mut silent: Vec<usize> = Vec::new();
    let mut last_error: Option<AppError> = None;
    for (i, w) in windows.iter().enumerate() {
        let shares_a_page = i > 0 && windows[i - 1].last >= w.first;
        let (text, whole) = if shares_a_page || i == 0 {
            (window_text(pages, *w), false)
        } else {
            window_with_tail(pages, *w, tail_budget)
        };
        carries_edge.push(whole);
        match provider.extract_clauses(&text, contract_type).await {
            Ok(r) => {
                let named = r.clauses.iter().any(|c| c.is_named());
                good.push(named);
                if !named {
                    silent.extend(w.first..=w.last);
                }
                parts.push(r);
            }
            // The parts that were read before a stop are not kept.
            Err(e @ AppError::Stopped(_)) => return Err(e),
            Err(e) => {
                good.push(false);
                last_error = Some(e);
            }
        }
    }
    if !good.contains(&true) {
        return Err(last_error.unwrap_or_else(|| {
            AppError::AiProvider(
                "The model did not name a single clause, so the contract does not count as read. Try again or use another model.".to_string(),
            )
        }));
    }
    // The windows that answered, also those that named no clause.
    let windows_ok = parts.len() as i32;
    let good_windows = || windows.iter().zip(&carries_edge).zip(&good).filter(|(_, good)| **good).map(|(w, _)| w);
    let was_read = |page: usize| good_windows().any(|(w, _)| (w.first..=w.last).contains(&page));
    let read: Vec<i32> = (0..pages.len()).filter(|p| was_read(*p)).map(|p| pages[p].number as i32).collect();

    // An edge is seen by a good window that holds the pages on both sides of it, or that carries the
    // end of the page before it from where a clause starts. A clause over any other edge between two
    // read pages may have been cut in two. An edge of an unread page is told by that page.
    let edge_seen = |page: usize| {
        good_windows().any(|(w, carries)| (w.first <= page && page < w.last) || (w.first == page + 1 && *carries))
    };
    let split_edges: Vec<i32> = (1..pages.len())
        .map(|next| next - 1)
        .filter(|page| was_read(*page) && was_read(page + 1) && !edge_seen(*page))
        .map(|page| pages[page].number as i32)
        .collect();
    silent.retain(|page| !was_read(*page));
    let silent: Vec<i32> = silent.iter().map(|page| pages[*page].number as i32).collect();

    let mut merged = merge(parts, contract_type, all_pages);
    let mut notes = merged.coverage.take().map(|c| c.notes).unwrap_or_default();
    if paged && !silent.is_empty() {
        notes.push(format!("The model named no clause on page {}, so that does not count as read", page_ranges(&silent)));
    }
    let page_count = if paged { all_pages.len() as i32 } else { 0 };
    // Text without page numbers can never be shown to be the whole contract.
    let complete = paged && windows_ok as usize == windows.len() && read.len() == all_pages.len() && split_edges.is_empty();
    merged.coverage = Some(Coverage {
        page_count,
        read_pages: if paged { read } else { Vec::new() },
        windows_total: windows.len() as i32,
        windows_ok,
        paged,
        complete,
        empty_pages,
        thin_pages,
        split_edges,
        notes,
    });
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(sizes: &[usize]) -> Vec<ReadPage> {
        sizes
            .iter()
            .enumerate()
            .map(|(i, n)| ReadPage { number: i as u32 + 1, text: "x".repeat(*n) })
            .collect()
    }

    fn spans(w: &[Window]) -> Vec<(usize, usize)> {
        w.iter().map(|w| (w.first, w.last)).collect()
    }

    #[test]
    fn no_budget_means_one_window_over_everything() {
        let w = plan_windows(&pages(&[100; 5]), None, MAX_WINDOWS);
        assert_eq!(spans(&w), vec![(0, 4)]);
    }

    #[test]
    fn windows_overlap_by_one_page() {
        // Each page costs 100 + marker (9) + 1 = 110. A budget of 330 holds three pages.
        let w = plan_windows(&pages(&[100; 7]), Some(330), MAX_WINDOWS);
        assert_eq!(spans(&w), vec![(0, 2), (2, 4), (4, 6)]);
    }

    #[test]
    fn a_window_of_one_page_does_not_stall() {
        let w = plan_windows(&pages(&[100; 4]), Some(115), MAX_WINDOWS);
        assert_eq!(spans(&w), vec![(0, 0), (1, 1), (2, 2), (3, 3)]);
    }

    #[test]
    fn at_most_twelve_windows_so_a_long_contract_is_left_partly_unread() {
        // Two pages fit (page markers are a byte longer from page 10 on), so window k is pages k and k+1.
        let w = plan_windows(&pages(&[100; 30]), Some(230), MAX_WINDOWS);
        assert_eq!(w.len(), 12);
        assert_eq!(w.last().unwrap().last, 12);
        let one = plan_windows(&pages(&[100; 30]), Some(230), 1);
        assert_eq!(spans(&one), vec![(0, 1)]);
    }

    #[test]
    fn every_page_is_in_some_window_when_windows_suffice() {
        let p = pages(&[300, 50, 700, 120, 400, 90, 250]);
        let w = plan_windows(&p, Some(900), MAX_WINDOWS);
        let mut seen = vec![false; p.len()];
        for win in &w {
            for s in seen.iter_mut().take(win.last + 1).skip(win.first) {
                *s = true;
            }
        }
        assert!(seen.iter().all(|s| *s), "{w:?}");
    }

    #[test]
    fn window_text_marks_pages() {
        let p = vec![
            ReadPage { number: 3, text: "alpha".into() },
            ReadPage { number: 4, text: "beta".into() },
        ];
        assert_eq!(window_text(&p, Window { first: 0, last: 1 }), "[Page 3]\nalpha\n[Page 4]\nbeta\n");
    }

    fn clause(t: &str, text: &str) -> ExtractedClause {
        ExtractedClause {
            clause_type: t.into(),
            title: t.into(),
            text: text.into(),
            section_reference: None,
            importance: "medium".into(),
        }
    }

    fn part(parties: &[&str], clauses: Vec<ExtractedClause>) -> ExtractionResponse {
        ExtractionResponse {
            parties: parties.iter().map(|s| s.to_string()).collect(),
            effective_date: None,
            termination_date: None,
            clauses,
            contract_type: "lease".into(),
            raw_json: "{}".into(),
            coverage: None,
            unconfirmed_types: vec![],
        }
    }

    #[test]
    fn merge_keeps_an_overlapping_clause_once() {
        let a = part(&["Acme Ltd"], vec![clause("rent_and_payment", "Rent is due monthly.")]);
        let b = part(
            &["ACME LTD", "Bolt Inc"],
            vec![
                clause("rent_and_payment", "Rent is due monthly."),
                clause("governing_law", "The law of Exampleland governs."),
            ],
        );
        let m = merge(vec![a, b], &ContractType::Lease, &[]);
        assert_eq!(m.clauses.len(), 2);
        assert_eq!(m.parties, vec!["Acme Ltd", "Bolt Inc"]);
        assert!(m.raw_json.is_empty());
    }

    #[test]
    fn two_clauses_of_one_type_with_different_text_both_stay() {
        let a = part(&[], vec![clause("use_restrictions", "No pets.")]);
        let b = part(&[], vec![clause("use_restrictions", "No smoking indoors.")]);
        assert_eq!(merge(vec![a, b], &ContractType::Lease, &[]).clauses.len(), 2);
    }

    // ---- reading with a fake provider ----

    use std::sync::Mutex;
    use crate::ai::{RiskAssessmentResponse};

    struct Fake {
        budget: Option<usize>,
        /// Windows (0-based call numbers) that fail.
        fail: Vec<usize>,
        /// Windows that answer with a filler instead of a clause.
        silent: Vec<usize>,
        seen: Mutex<Vec<String>>,
        dates: Vec<Option<String>>,
    }

    impl Fake {
        fn new(budget: Option<usize>, fail: &[usize]) -> Arc<Fake> {
            Self::silent(budget, fail, &[])
        }

        fn silent(budget: Option<usize>, fail: &[usize], silent: &[usize]) -> Arc<Fake> {
            Arc::new(Fake { budget, fail: fail.to_vec(), silent: silent.to_vec(), seen: Mutex::new(vec![]), dates: vec![] })
        }
    }

    #[async_trait::async_trait]
    impl AiProvider for Fake {
        fn name(&self) -> &str { "fake" }
        async fn text_budget_bytes(&self, _c: &ContractType) -> AppResult<Option<usize>> { Ok(self.budget) }
        async fn extract_clauses(&self, text: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
            let n = {
                let mut seen = self.seen.lock().unwrap();
                seen.push(text.to_string());
                seen.len() - 1
            };
            if self.fail.contains(&n) {
                return Err(AppError::AiProvider("window failed".into()));
            }
            let clauses = vec![clause("other", if self.silent.contains(&n) { "Not specified." } else { "Lorem ipsum." })];
            let mut r = part(&[], clauses);
            r.effective_date = self.dates.get(n).cloned().flatten();
            Ok(r)
        }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    fn words(n: usize, tag: &str) -> String {
        let mut t = String::new();
        while t.len() < n {
            t.push_str("lorem ipsum ");
        }
        t.push_str(tag);
        t
    }

    fn lettered(sizes: &[usize]) -> Vec<ReadPage> {
        sizes.iter().enumerate().map(|(i, n)| ReadPage { number: i as u32 + 1, text: words(*n, &format!(" END{}", i + 1)) }).collect()
    }

    #[tokio::test]
    async fn unpaged_text_is_never_called_complete() {
        let fake = Fake::new(None, &[]);
        let p: Arc<dyn AiProvider> = fake;
        let r = read_contract(&p, &[ReadPage { number: 0, text: "Some lease text.".into() }], &ContractType::Lease, MAX_WINDOWS).await.unwrap();
        let c = r.coverage.unwrap();
        assert!(!c.paged && !c.complete);
        assert_eq!(c.line(), "Read the stored text; pages could not be checked");
    }

    #[tokio::test]
    async fn a_window_that_fails_in_the_middle_leaves_its_pages_unread() {
        // One page per window (a budget a little over one page, no tail), the second window fails.
        let pages = lettered(&[900, 900, 900]);
        let fake = Fake::new(Some(1100), &[1]);
        let p: Arc<dyn AiProvider> = fake.clone();
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!((c.windows_total, c.windows_ok), (3, 2));
        assert_eq!(c.read_pages, vec![1, 3]);
        assert!(!c.complete);
        assert!(c.line().starts_with("Read pages 1, 3 of 3"), "{}", c.line());
    }

    async fn coverage_of(pages: &[ReadPage], fake: Arc<Fake>) -> Coverage {
        let p: Arc<dyn AiProvider> = fake;
        read_contract(&p, pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap()
    }

    #[tokio::test]
    async fn an_edge_that_only_a_failed_window_saw_is_told() {
        // Two pages per window: (1, 2), (2, 3), (3, 4), (4, 5), (5, 6). The third one fails, and its
        // neighbours have read both of its pages, but not what runs from page 3 into page 4.
        let pages = lettered(&[900; 6]);
        let c = coverage_of(&pages, Fake::new(Some(2000), &[2])).await;
        assert_eq!((c.windows_total, c.windows_ok), (5, 4));
        assert_eq!(c.read_pages, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(c.split_edges, vec![3]);
        assert!(!c.complete);
        assert_eq!(c.line(), "Read pages 1-6 of 6. A clause running over the edge after page 3 may have been cut in two. Part of the reading failed. Run the analysis again.");
        // With no failure every edge was seen.
        let c = coverage_of(&pages, Fake::new(Some(2000), &[])).await;
        assert!(c.complete && c.split_edges.is_empty(), "{c:?}");
    }

    #[tokio::test]
    async fn a_failed_window_of_one_shared_page_does_not_hide_the_edge_after_it() {
        // Windows (1, 2), (2) and (3): page 3 is too big to share a window with page 2.
        let pages = lettered(&[900, 900, 1800]);
        let c = coverage_of(&pages, Fake::new(Some(2000), &[1])).await;
        assert_eq!((c.windows_total, c.windows_ok), (3, 2));
        assert_eq!(c.read_pages, vec![1, 2, 3]);
        assert_eq!(c.split_edges, vec![2]);
        assert!(!c.complete);
    }

    #[tokio::test]
    async fn an_answer_without_a_clause_does_not_count_as_read() {
        let pages = lettered(&[900; 4]);
        // Windows (1, 2), (2, 3), (3, 4): the last one names nothing, so page 4 was not read.
        let c = coverage_of(&pages, Fake::silent(Some(2000), &[], &[2])).await;
        assert_eq!((c.read_pages.clone(), c.windows_ok, c.complete), (vec![1, 2, 3], 3, false));
        assert!(c.line().ends_with("The model named no clause on page 4, so that does not count as read"), "not told to run it again: {}", c.line());
        // The middle one: both pages were read elsewhere, the edge between them was not.
        let c = coverage_of(&pages, Fake::silent(Some(2000), &[], &[1])).await;
        assert_eq!((c.split_edges.clone(), c.complete), (vec![2], false));
        // No clause at all is no reading.
        let p: Arc<dyn AiProvider> = Fake::silent(None, &[], &[0]);
        let e = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap_err();
        assert!(e.to_string().contains("did not name a single clause"), "{e}");
    }

    #[test]
    fn a_quote_that_stands_in_the_contract_wins_over_a_longer_one_that_does_not() {
        let text = "The deposit is 1,450 dollars. It is held in a separate account.\n\u{2610} The Landlord pays for repairs.";
        let pages = [ReadPage { number: 1, text: text.into() }];
        let short = "The deposit is 1,450 dollars.";
        let altered = "The deposit is 1,450 dollars. It is held in a separate account for ten years.";
        let long = "The deposit is 1,450 dollars. It is held in a separate account.";
        let kept = |quotes: &[&str]| -> Vec<String> {
            let parts = quotes.iter().map(|q| part(&[], vec![clause("security_deposit", q)])).collect();
            merge(parts, &ContractType::Lease, &pages).clauses.into_iter().map(|c| c.text).collect()
        };
        assert_eq!(kept(&[short, altered]), [short]);
        assert_eq!(kept(&[altered, short]), [short]);
        assert_eq!(kept(&[short, long]), [long], "both stand there, so the longer one stays");
        assert_eq!(kept(&[altered, short, long]), [long]);
        // Words behind a tick mark stand there too, but a quote with its mark is worth more.
        let (unmarked, marked) = ("The Landlord pays for repairs.", "\u{2610} The Landlord pays for repairs.");
        let invented = "The Landlord pays for repairs. He also pays for the garden.";
        for order in [[unmarked, invented], [invented, unmarked]] {
            assert_eq!(kept(&order), [unmarked]);
        }
        for order in [[unmarked, marked], [marked, unmarked]] {
            assert_eq!(kept(&order), [marked]);
        }
    }

    #[tokio::test]
    async fn a_blank_page_is_never_sent_and_never_counted_read() {
        let mut pages = lettered(&[300, 300, 300]);
        pages[1].text = "   \n 12 \n".into();
        let fake = Fake::new(None, &[]);
        let p: Arc<dyn AiProvider> = fake.clone();
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.empty_pages, vec![2]);
        assert_eq!(c.read_pages, vec![1, 3]);
        assert!(!c.complete);
        assert!(c.line().contains("Page 2 has no text"), "{}", c.line());
        assert!(!fake.seen.lock().unwrap()[0].contains("[Page 2]"));
    }

    /// A page of about `n` bytes, in wrapped lines, whose last 900 bytes or so are a numbered
    /// section that starts after a finished sentence.
    fn sectioned(n: usize, tag: &str) -> String {
        format!("{}.\n8. Rent is due monthly. {}", words(n - 900, ""), words(900, tag))
    }

    #[tokio::test]
    async fn a_page_with_only_a_stamp_counts_as_read_but_is_marked() {
        let mut pages = lettered(&[300, 300]);
        pages[1].text = "RECEIVED".into();
        let p: Arc<dyn AiProvider> = Fake::new(None, &[]);
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.thin_pages, vec![2]);
        assert!(c.complete);
        assert!(c.line().contains("Page 2 has very little text"), "{}", c.line());
    }

    #[tokio::test]
    async fn the_tail_of_the_previous_page_crosses_an_edge_that_no_window_shares() {
        // Pages of about 3000 bytes, budget 5000: one page fits a window, and the tail fits too.
        let pages: Vec<ReadPage> = (1..=3)
            .map(|i| ReadPage { number: i, text: sectioned(3000, &format!(" END{i}")) })
            .collect();
        let fake = Fake::new(Some(5000), &[]);
        let p: Arc<dyn AiProvider> = fake.clone();
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.windows_total, 3);
        assert!(c.complete && c.split_edges.is_empty(), "the tail starts at a numbered section: {c:?}");
        let seen = fake.seen.lock().unwrap();
        assert!(!seen[0].contains("repeated"));
        assert!(seen[1].starts_with("[End of page 1"), "{}", &seen[1][..60]);
        assert!(!seen[1].contains("stays whole"), "the marker promises nothing");
        assert!(seen[1].contains("END1"), "the end of page 1 is in window 2");
        assert!(seen[1].contains("[Page 2]") && !seen[1].contains("END3"));
        assert!(seen[2].contains("END2"));
    }

    async fn edges_of(first_page: String) -> Vec<i32> {
        let pages = vec![ReadPage { number: 1, text: first_page }, ReadPage { number: 2, text: words(3000, " END2") }];
        let p: Arc<dyn AiProvider> = Fake::new(Some(5000), &[]);
        read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap().split_edges
    }

    #[tokio::test]
    async fn a_tail_that_starts_mid_sentence_does_not_count_as_covering_the_edge() {
        let pages = lettered(&[3000, 3000]);
        let p: Arc<dyn AiProvider> = Fake::new(Some(5000), &[]);
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.split_edges, vec![1]);
        assert!(!c.complete);
    }

    #[tokio::test]
    async fn wrapped_lines_inside_a_long_clause_do_not_pass_as_a_clause_start() {
        // Each line follows a line that ends a sentence, so only the shape of the line can refuse it.
        for line in [
            "Section 12 shall survive termination of this Lease.",
            "30. days after notice the Tenant may cure the default.",
            "1.5 times the monthly rent is due as a late charge.",
            "7.4 The Indemnitor shall defend the Landlord.",
        ] {
            let text = format!("{}.\n{line}\n{}", words(1800, ""), words(900, " END1"));
            assert_eq!(edges_of(text).await, vec![1], "{line}");
        }
    }

    #[tokio::test]
    async fn real_clause_starts_after_a_finished_sentence_count() {
        for line in ["8. Rent is due monthly.", "Section 8. Rent", "Section 8: Rent", "Section 8 Rent"] {
            let text = format!("{}.\n{line}\n{}", words(1800, ""), words(900, " END1"));
            assert!(edges_of(text).await.is_empty(), "{line}");
        }
        // The same line after an unfinished sentence is only a wrapped line.
        let wrapped = format!("{}\n8. Rent is due monthly.\n{}", words(1800, ""), words(900, " END1"));
        assert_eq!(edges_of(wrapped).await, vec![1]);
    }

    #[tokio::test]
    async fn tails_never_cost_a_page() {
        // 40 pages: the plan uses the full budget, so no page is read less than without tails.
        for size in [2400usize, 3000, 4500] {
            let pages = lettered(&[size; 40]);
            let expected: usize = {
                let mut seen = std::collections::BTreeSet::new();
                for w in plan_windows(&pages, Some(10_150), MAX_WINDOWS) {
                    seen.extend(w.first..=w.last);
                }
                seen.len()
            };
            let p: Arc<dyn AiProvider> = Fake::new(Some(10_150), &[]);
            let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
            assert!(c.read_pages.len() >= expected, "{size}: {} < {expected}", c.read_pages.len());
        }
    }

    #[test]
    fn the_tail_is_cut_to_the_room_the_marker_and_window_leave() {
        // A page of 9000 bytes fits a budget of 10000 alone, but not with a full tail.
        let pages = vec![
            ReadPage { number: 1, text: sectioned(3000, " END1") },
            ReadPage { number: 2, text: words(9000, " END2") },
        ];
        let w = Window { first: 1, last: 1 };
        let (text, _) = window_with_tail(&pages, w, Some(10_000));
        assert!(text.len() <= 10_000, "{} bytes does not fit the budget", text.len());
        assert!(text.contains("END1"));
        // With no room at all, there is no tail and the edge is not covered.
        let (text, whole) = window_with_tail(&pages, w, Some(9_050));
        assert!(!text.contains("repeated") && !whole);
    }

    #[tokio::test]
    async fn an_edge_that_cannot_carry_a_tail_is_recorded_in_the_coverage() {
        let pages = lettered(&[1500, 1500, 1500]);
        let p: Arc<dyn AiProvider> = Fake::new(Some(2000), &[]);
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.split_edges, vec![1, 2]);
        assert!(!c.complete);
        assert!(c.line().contains("after page 1-2 may have been cut in two"), "{}", c.line());
    }

    #[tokio::test]
    async fn two_dates_that_disagree_are_both_named() {
        let pages = lettered(&[900, 900]);
        let mut fake = Fake { budget: Some(1100), fail: vec![], silent: vec![], seen: Mutex::new(vec![]), dates: vec![Some("2026-01-01".into()), Some("2026-02-01".into())] };
        fake.budget = Some(1100);
        let p: Arc<dyn AiProvider> = Arc::new(fake);
        let r = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap();
        assert_eq!(r.effective_date.as_deref(), Some("2026-01-01"));
        let c = r.coverage.unwrap();
        assert!(c.line().contains("2026-01-01 and 2026-02-01"), "{}", c.line());
    }
}
