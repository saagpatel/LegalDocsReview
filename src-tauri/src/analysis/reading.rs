//! Reading a contract in windows of whole pages, and saying how much was read.
//!
//! A window is a run of whole pages that fits the model's text budget. A window of two or more
//! pages shares its last page with the next window. A window of a single page shares none, so a
//! clause over that page edge may be cut in two: the edge is recorded in the coverage and the
//! reading is not called complete. There are at most [`MAX_WINDOWS`] windows, and the answers are
//! merged. Coverage is the union of the pages of windows that came back as valid JSON, nothing more.

use std::sync::Arc;

use crate::ai::{AiProvider, ContractType, Coverage, ExtractedClause, ExtractionResponse};
use crate::error::{AppError, AppResult};

pub const MAX_WINDOWS: usize = 12;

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

/// Merge window answers: the same clause seen in two overlapping windows is kept once.
pub fn merge(parts: Vec<ExtractionResponse>, contract_type: &ContractType) -> ExtractionResponse {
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
        merged.effective_date = merged.effective_date.or(part.effective_date);
        merged.termination_date = merged.termination_date.or(part.termination_date);
        for c in part.clauses {
            match merged.clauses.iter_mut().find(|m| same_clause(m, &c)) {
                Some(existing) => {
                    if c.text.len() > existing.text.len() {
                        *existing = c;
                    }
                }
                None => merged.clauses.push(c),
            }
        }
    }
    merged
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
/// Fails only if no window returned a usable answer.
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
    let pages = &with_text[..];
    let budget = provider.text_budget_bytes(contract_type).await?;
    let windows = plan_windows(pages, budget, max_windows);
    let mut parts = Vec::new();
    let mut ok_windows: Vec<bool> = Vec::new();
    let mut read: Vec<i32> = Vec::new();
    let mut last_error: Option<AppError> = None;
    for w in &windows {
        let text = window_text(pages, *w);
        match provider.extract_clauses(&text, contract_type).await {
            Ok(r) => {
                parts.push(r);
                ok_windows.push(true);
                for p in &pages[w.first..=w.last] {
                    if !read.contains(&(p.number as i32)) {
                        read.push(p.number as i32);
                    }
                }
            }
            Err(e) => {
                ok_windows.push(false);
                last_error = Some(e);
            }
        }
    }
    if parts.is_empty() {
        return Err(last_error.unwrap_or_else(|| {
            AppError::AiProvider("The model did not read any part of the contract".to_string())
        }));
    }
    read.sort_unstable();

    // An edge between two windows that share no page may cut a clause in two.
    let mut split_edges: Vec<i32> = Vec::new();
    if paged {
        for i in 1..windows.len() {
            let shares_a_page = windows[i - 1].last >= windows[i].first;
            if !shares_a_page && ok_windows[i - 1] && ok_windows[i] {
                split_edges.push(pages[windows[i].first - 1].number as i32);
            }
        }
    }

    let windows_ok = parts.len() as i32;
    let mut merged = merge(parts, contract_type);
    let page_count = if paged { all_pages.len() as i32 } else { 0 };
    // Text without page numbers can never be shown to be the whole contract.
    let complete = paged && read.len() == all_pages.len() && split_edges.is_empty();
    merged.coverage = Some(Coverage {
        page_count,
        read_pages: if paged { read } else { Vec::new() },
        windows_total: windows.len() as i32,
        windows_ok,
        paged,
        complete,
        empty_pages,
        split_edges,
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
        let m = merge(vec![a, b], &ContractType::Lease);
        assert_eq!(m.clauses.len(), 2);
        assert_eq!(m.parties, vec!["Acme Ltd", "Bolt Inc"]);
        assert!(m.raw_json.is_empty());
    }

    #[test]
    fn two_clauses_of_one_type_with_different_text_both_stay() {
        let a = part(&[], vec![clause("use_restrictions", "No pets.")]);
        let b = part(&[], vec![clause("use_restrictions", "No smoking indoors.")]);
        assert_eq!(merge(vec![a, b], &ContractType::Lease).clauses.len(), 2);
    }

    // ---- reading with a fake provider ----

    use std::sync::Mutex;
    use crate::ai::{ComparisonResponse, RiskAssessmentResponse};

    struct Fake {
        budget: Option<usize>,
        fail: Vec<usize>,
        seen: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(budget: Option<usize>, fail: &[usize]) -> Arc<Fake> {
            Arc::new(Fake { budget, fail: fail.to_vec(), seen: Mutex::new(vec![]) })
        }
    }

    #[async_trait::async_trait]
    impl AiProvider for Fake {
        fn name(&self) -> &str { "fake" }
        async fn text_budget_bytes(&self, _c: &ContractType) -> AppResult<Option<usize>> { Ok(self.budget) }
        async fn extract_clauses(&self, text: &str, _c: &ContractType) -> AppResult<ExtractionResponse> {
            let mut seen = self.seen.lock().unwrap();
            seen.push(text.to_string());
            if self.fail.contains(&(seen.len() - 1)) {
                return Err(AppError::AiProvider("window failed".into()));
            }
            Ok(part(&[], vec![]))
        }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
        async fn compare_documents(&self, _a: &str, _b: &str, _c: &ContractType) -> AppResult<ComparisonResponse> { unreachable!() }
        async fn generate_summary(&self, _e: &ExtractionResponse, _r: &RiskAssessmentResponse) -> AppResult<String> { unreachable!() }
    }

    fn words(n: usize, tag: &str) -> String {
        format!("{}{tag}", "lorem ipsum ".repeat(n / 12 + 1))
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
        // One page per window (a budget a little over one page), the second window fails.
        let pages = lettered(&[900, 900, 900]);
        let fake = Fake::new(Some(1100), &[1]);
        let p: Arc<dyn AiProvider> = fake.clone();
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!((c.windows_total, c.windows_ok), (3, 2));
        assert_eq!(c.read_pages, vec![1, 3]);
        assert!(!c.complete);
        assert!(c.line().starts_with("Read pages 1, 3 of 3"), "{}", c.line());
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

    #[tokio::test]
    async fn an_edge_between_single_page_windows_is_recorded_in_the_coverage() {
        let pages = lettered(&[1500, 1500, 1500]);
        let p: Arc<dyn AiProvider> = Fake::new(Some(2000), &[]);
        let c = read_contract(&p, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        assert_eq!(c.split_edges, vec![1, 2]);
        assert!(!c.complete);
        assert!(c.line().contains("after page 1-2 may have been cut in two"), "{}", c.line());
    }
}
