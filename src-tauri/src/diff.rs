//! Exact comparison of two contracts, word by word and in order, without a model.
//!
//! Line breaks and page breaks do not count, and neither does the shape of a quotation mark, a dash
//! or a ligature. Everything else does: a capital letter, a comma, a hyphen. Page numbers and lines
//! that run through the pages are left out and named in the answer. Whatever cannot be compared
//! word by word is reported whole. So nothing is ever skipped without a word.

use std::collections::BTreeSet;

use crate::quote_match::{as_written, edge_lines, is_page_number, loosely, PageText};

/// Two edits with at most this many equal words between them are one change.
const MERGE_GAP: usize = 3;
/// Equal words shown on each side of a change.
const CONTEXT: usize = 8;
/// Beyond this many edits a stretch is reported as one change instead of word by word.
const MAX_EDITS: usize = 3000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Same,
    Removed,
    Added,
}

/// One change with a few words around it, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub parts: Vec<(Op, String)>,
    /// The page the change is on in each contract, when page numbers are known.
    pub page_a: Option<u32>,
    pub page_b: Option<u32>,
}

/// A line at the page edges. "#" is a number that counts the pages, and the second part says how far
/// it is ahead of them, except for plain page numbers.
pub type Line = (String, Option<i64>);

/// What was read of one contract, and what was left out.
#[derive(Debug, Default)]
pub struct Read {
    /// For each page the letters that were compared.
    pub letters: Vec<usize>,
    /// Page numbers and running lines as they come, with the pages they stand on, counted from 0.
    pub left_out: Vec<(Line, Vec<usize>)>,
    /// For each page its running lines in order, without plain page numbers.
    running: Vec<Vec<Line>>,
}

/// Whether the running lines differ: page by page, or, when one contract has more pages, in their
/// order, in standing on odd or even pages only, and in the number of pages that lack them.
fn edges_differ(a: &Read, b: &Read) -> bool {
    let pattern = |read: &Read| {
        let lines = read.left_out.iter().filter(|(line, _)| read.running.iter().any(|page| page.contains(line)));
        let places = lines.map(|(line, on)| (line.clone(), only_side(on), missing(on, read.letters.len()).len())).collect::<BTreeSet<_>>();
        (places, read.running.iter().cloned().collect::<BTreeSet<_>>())
    };
    if a.running.len() == b.running.len() { a.running != b.running } else { pattern(a) != pattern(b) }
}

/// 0 or 1 for a line that stands on odd or on even pages only.
pub fn only_side(on: &[usize]) -> Option<usize> {
    Some(on[0] % 2).filter(|side| on.len() > 1 && on.iter().all(|p| p % 2 == *side))
}

/// The pages a line could stand on and does not. One of the odd pages does not lack on the even ones.
pub fn missing(on: &[usize], pages: usize) -> Vec<usize> {
    (0..pages).filter(|p| only_side(on).is_none_or(|side| p % 2 == side) && !on.contains(p)).collect()
}

#[derive(Debug, Default)]
pub struct Comparison {
    pub changes: Vec<Change>,
    pub a: Read,
    pub b: Read,
    /// Some stretch was too different to compare word by word and is shown as one change.
    pub coarse: bool,
    /// The lines left out at the page edges are not the same in both contracts.
    pub edges_differ: bool,
    /// Words broken at a line end in one contract only. Nobody can tell whether the hyphen belongs.
    pub broken: BTreeSet<String>,
}

struct Word {
    text: String,
    /// What the alignment goes by: without case and hyphens.
    key: String,
    page: u32,
    /// For a word put together from two halves at a line end: how it looks with the hyphen.
    joined: Option<String>,
}

fn word(text: String, page: u32, joined: Option<String>) -> Word {
    let key = loosely(&text);
    Word { text, key, page, joined }
}

fn same(a: &Word, b: &Word) -> bool {
    let (x, y) = (as_written(&a.text), as_written(&b.text));
    x == y || ((a.joined.is_some() || b.joined.is_some()) && x.replace('-', "") == y.replace('-', ""))
}

/// The words of a line. A long dash stands on its own, with or without spaces around it.
fn split(line: &str) -> Vec<String> {
    line.replace('\u{2014}', " \u{2014} ").split_whitespace().map(str::to_string).collect()
}

const HYPHENS: [char; 3] = ['-', '\u{2010}', '\u{00AD}'];

/// True for a word at a line end that may go on in the next line: "main-", "and/", "12-".
fn may_go_on(word: &str) -> bool {
    word.chars().count() > 1 && (word.ends_with(HYPHENS) || word.ends_with('/'))
}

/// The words of a contract, and what was left out.
fn read_words(pages: &[PageText]) -> (Vec<Word>, Read) {
    let edges = edge_lines(&pages.iter().map(|p| p.text).collect::<Vec<_>>(), true);
    let (mut words, mut read): (Vec<Word>, Read) = Default::default();
    // The last word of a line that may go on in the next one, and its page.
    let mut open: Option<(String, u32)> = None;
    for (page, edge) in pages.iter().zip(&edges) {
        let (mut letters, mut at, mut running) = (0, 0, vec![]);
        for line in page.text.split('\n') {
            let start = at;
            at += line.len() + 1;
            if let Some(line) = edge.iter().find(|l| l.start == start) {
                let ahead = line.ahead.filter(|n| *n != 1 || !is_page_number(&line.shape));
                let (page, plain) = (read.letters.len(), ahead.is_none() && is_page_number(&line.shape));
                let line = (line.shape.clone(), ahead);
                match read.left_out.iter_mut().find(|(l, _)| *l == line) {
                    Some((_, on)) => on.push(page),
                    None => read.left_out.push((line.clone(), vec![page])),
                }
                running.extend((!plain).then_some(line));
                continue;
            }
            letters += line.chars().filter(|c| c.is_alphabetic()).count();
            let mut line = split(line);
            if let (false, Some((head, from))) = (line.is_empty(), open.take_if(|_| !line.is_empty())) {
                let next = &line[0];
                let bare = head.trim_end_matches(HYPHENS);
                let in_a_word = bare.ends_with(char::is_alphabetic) && next.starts_with(char::is_alphabetic);
                let goes_on = in_a_word || head.ends_with('/') || (bare.ends_with(char::is_numeric) && next.starts_with(char::is_numeric));
                if goes_on {
                    let hyphened = format!("{head}{next}");
                    words.push(word(hyphened.clone(), from, in_a_word.then_some(hyphened)));
                    line.remove(0);
                } else {
                    words.push(word(head, from, None));
                }
            }
            if line.last().is_some_and(|w| may_go_on(w)) {
                open = line.pop().map(|w| (w, page.page));
            }
            words.extend(line.into_iter().map(|w| word(w, page.page, None)));
        }
        read.letters.push(letters);
        read.running.push(running);
    }
    words.extend(open.map(|(w, page)| word(w, page, None)));
    (words, read)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Keep,
    Del,
    Ins,
}

/// The shortest edit script (Myers), or `None` when it takes more than `max` edits.
fn shortest_script<T: PartialEq>(a: &[T], b: &[T], max: usize) -> Option<Vec<Edit>> {
    let (n, m) = (a.len() as i32, b.len() as i32);
    let limit = max.min(a.len() + b.len()) as i32;
    let at = |k: i32| (k + limit + 1) as usize;
    let mut reach = vec![0i32; 2 * limit as usize + 3];
    let mut rounds: Vec<Vec<i32>> = Vec::new();
    let down = |reach: &dyn Fn(i32) -> i32, k: i32, d: i32| k == -d || (k != d && reach(k - 1) < reach(k + 1));
    let last = 'search: {
        for d in 0..=limit {
            rounds.push(reach[at(-d)..=at(d)].to_vec());
            for k in (-d..=d).step_by(2) {
                let mut x = if down(&|k| reach[at(k)], k, d) { reach[at(k + 1)] } else { reach[at(k - 1)] + 1 };
                while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                    x += 1;
                }
                reach[at(k)] = x;
                if x >= n && x - k >= m {
                    break 'search Some(d);
                }
            }
        }
        None
    }?;
    let mut script = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=last).rev() {
        let round = &rounds[d as usize];
        let reach = |k: i32| round.get((k + d) as usize).copied().unwrap_or(0);
        let is_down = down(&reach, x - y, d);
        let from = if is_down { x - y + 1 } else { x - y - 1 };
        let (px, py) = (reach(from), reach(from) - from);
        while x > px && y > py {
            script.push(Edit::Keep);
            x -= 1;
            y -= 1;
        }
        script.push(if is_down { Edit::Ins } else { Edit::Del });
        (x, y) = (px, py);
    }
    script.extend(std::iter::repeat_n(Edit::Keep, x as usize));
    script.reverse();
    Some(script)
}

/// Compare two stretches word by word. The flag says whether that was too much, in which case the
/// whole stretch counts as removed and added.
fn word_script(a: &[Word], b: &[Word]) -> (Vec<Edit>, bool) {
    let start = a.iter().zip(b).take_while(|(x, y)| x.key == y.key).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x.key == y.key).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let keys = |words: &[Word]| words.iter().map(|w| w.key.clone()).collect::<Vec<_>>();
    let middle = shortest_script(&keys(a), &keys(b), MAX_EDITS);
    let coarse = middle.is_none() && !a.is_empty() && !b.is_empty();
    let middle = middle.unwrap_or_else(|| [vec![Edit::Del; a.len()], vec![Edit::Ins; b.len()]].concat());
    ([vec![Edit::Keep; start], middle, vec![Edit::Keep; end]].concat(), coarse)
}

/// A run of words that differ: `a[a0..a1]` became `b[b0..b1]`.
#[derive(Clone, Copy)]
struct Run {
    a0: usize,
    a1: usize,
    b0: usize,
    b1: usize,
}

fn text(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

pub fn compare(pages_a: &[PageText], pages_b: &[PageText]) -> Comparison {
    let ((a, read_a), (b, read_b)) = (read_words(pages_a), read_words(pages_b));
    let (script, coarse) = word_script(&a, &b);

    let mut broken = BTreeSet::new();
    let mut runs: Vec<Run> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for step in script {
        // The alignment ignores case and hyphens. A pair that differs in them is a change after all.
        let kept = step == Edit::Keep && same(&a[i], &b[j]);
        let (di, dj) = (usize::from(step != Edit::Ins), usize::from(step != Edit::Del));
        if kept && a[i].joined.is_some() != b[j].joined.is_some() {
            broken.extend(a[i].joined.clone().or(b[j].joined.clone()));
        }
        if !kept {
            match runs.last_mut() {
                Some(r) if r.a1 == i && r.b1 == j => (r.a1, r.b1) = (i + di, j + dj),
                _ => runs.push(Run { a0: i, a1: i + di, b0: j, b1: j + dj }),
            }
        }
        i += di;
        j += dj;
    }

    let mut groups: Vec<Vec<Run>> = Vec::new();
    for run in runs {
        match groups.last_mut() {
            Some(g) if run.a0 - g[g.len() - 1].a1 <= MERGE_GAP => g.push(run),
            _ => groups.push(vec![run]),
        }
    }

    let mut changes: Vec<Change> = Vec::new();
    for (n, group) in groups.iter().enumerate() {
        let (first, last) = (group[0], group[group.len() - 1]);
        let before = n.checked_sub(1).map_or(0, |n| groups[n][groups[n].len() - 1].a1).max(first.a0.saturating_sub(CONTEXT));
        let after = groups.get(n + 1).map_or(a.len(), |g| g[0].a0).min(last.a1 + CONTEXT);
        let mut parts = vec![(Op::Same, text(&a[before..first.a0]))];
        for (k, run) in group.iter().enumerate() {
            parts.push((Op::Removed, text(&a[run.a0..run.a1])));
            parts.push((Op::Added, text(&b[run.b0..run.b1])));
            parts.push((Op::Same, text(&a[run.a1..group.get(k + 1).map_or(after, |next| next.a0)])));
        }
        parts.retain(|(_, text)| !text.is_empty());
        // A side with no words of its own is placed by the word before the change.
        let page = |words: &[Word], from: usize, to: usize| {
            words.get(if to > from { from } else { from.saturating_sub(1) }).map(|w| w.page).filter(|p| *p > 0)
        };
        changes.push(Change { parts, page_a: page(&a, first.a0, last.a1), page_b: page(&b, first.b0, last.b1) });
    }
    Comparison { changes, edges_differ: edges_differ(&read_a, &read_b), a: read_a, b: read_b, coarse, broken }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages<S: AsRef<str>>(texts: &[S]) -> Vec<PageText<'_>> {
        texts.iter().enumerate().map(|(i, t)| PageText { page: i as u32 + 1, text: t.as_ref() }).collect()
    }

    fn changes(a: &[&str], b: &[&str]) -> Vec<Change> {
        compare(&pages(a), &pages(b)).changes
    }

    fn of(c: &Change, op: Op) -> String {
        c.parts.iter().filter(|p| p.0 == op).map(|p| p.1.as_str()).collect::<Vec<_>>().join(" / ")
    }

    #[test]
    fn one_changed_word_is_one_change_with_its_words_around_it() {
        let a = "2.1 The Tenant shall not keep animals. 2.2 Rent is $1,450.00 a month, payable in advance.";
        for (from, to) in [("not ", ""), ("shall", "may"), ("$1,450.00", "$1,540.00"), ("month,", "month"), ("Tenant", "tenant"), ("in advance", "in arrears")] {
            let b = a.replacen(from, to, 1);
            let found = changes(&[a], &[&b]);
            assert_eq!(found.len(), 1, "{from} -> {to}");
            assert!(a.contains(&of(&found[0], Op::Removed)) && b.contains(&of(&found[0], Op::Added)));
            assert_eq!(changes(&[&b], &[a]).len(), 1, "and the other way round");
        }
        let c = &changes(&[a], &[&a.replace("not ", "")])[0];
        assert_eq!(c.parts, vec![(Op::Same, "2.1 The Tenant shall".into()), (Op::Removed, "not".into()), (Op::Same, "keep animals. 2.2 Rent is $1,450.00 a month,".into())]);
        assert_eq!((c.page_a, c.page_b), (Some(1), Some(1)));
    }

    #[test]
    fn line_breaks_page_breaks_and_type_shapes_are_not_changes() {
        let a = ["3.1 The Tenant shall main-\ntain the \u{201C}Premises\u{201D} in a well-\nkept state and return the keys and all", "access cards on the \u{FB01}rst day."];
        let b = ["3.1 The Tenant shall maintain the\n\"Premises\" in a well-kept state and\nreturn the keys and all access cards on", "the first", "day."];
        assert_eq!(changes(&a, &b), vec![]);
        assert_eq!(changes(&["The Tenant may re-sign the lease."], &["The Tenant may resign the lease."]).len(), 1, "a hyphen inside a line counts");
    }

    #[test]
    fn running_lines_and_page_numbers_are_left_out_and_named() {
        let page = |head: &str, body: &str, foot: String| format!("{head}\n{body}\n{foot}");
        let a: Vec<String> = (1..=3).map(|n| page("Lease, draft 1", &format!("{n}.1 Clause {n} stays."), format!("Page {n} of 3"))).collect();
        let b: Vec<String> = (1..=3).map(|n| page("Lease, draft 2", &format!("{n}.1 Clause {n} stays."), format!("- {n} -"))).collect();
        let result = compare(&pages(&a), &pages(&b));
        assert_eq!(result.changes, vec![]);
        let named = |read: &Read| read.left_out.iter().map(|((line, _), on)| format!("{line} ({})", on.len())).collect::<Vec<_>>();
        assert_eq!((named(&result.a), named(&result.b)), (vec!["Lease, draft 1 (3)".into(), "Page # of # (3)".into()], vec!["Lease, draft 2 (3)".into(), "- # - (3)".into()]));
        assert!(result.edges_differ);
        // Left and right pages, and other page counts, make no difference.
        let book = |pages: usize| (1..=pages).map(|n| format!("{}\nClause {n} of this lease stays.\n{n}", ["Right", "Left"][n % 2])).collect::<Vec<_>>();
        assert!(!compare(&pages(&book(9)), &pages(&book(12))).edges_differ);
    }

    /// Every kind of edit at a page edge, in a header or in a sign: shown as a change or named as a
    /// difference in what was left out. None is silent.
    #[test]
    fn no_edit_at_a_page_edge_is_silent() {
        let page = |head: &str, n: usize, last: &str| format!("{head}\nClause {n} says that the Tenant keeps the unit clean,\nand so on in line {n}{n}\nup to this one {n}{n}{n}.\nIt ends with\n{last}\nPage {n} of 5");
        let contract = |head: &dyn Fn(usize) -> String, last: &dyn Fn(usize) -> String| (1..=5).map(|n| page(&head(n), n, &last(n))).collect::<Vec<_>>();
        let plain = |n: usize| format!("words {n}");
        let on_third = |text: &'static str| move |n: usize| if n == 3 { text.to_string() } else { format!("words {n}") };
        for (from, to) in [("5/12", "6/12"), ("1/3", "2/3"), ("12/2031", "12/2032"), ("2 of 3", "2 of 5"), ("30", "60"), ("Page 3", "Page 4"), ("$1,450.00", "$9,450.00"), ("not", "words"), ("\u{25CF} Yes \u{25CB} No", "\u{25CB} Yes \u{25CF} No")] {
            let (a, b) = (contract(&plain, &on_third(from)), contract(&plain, &on_third(to)));
            let result = compare(&pages(&a), &pages(&b));
            assert!(!result.changes.is_empty(), "{from} -> {to} is not shown");
            assert_eq!((result.changes[0].page_a, result.changes[0].page_b), (Some(3), Some(3)), "{from}");
        }
        type Head = fn(usize) -> String;
        let heads: [(Head, Head); 11] = [
            (|_| "Lease of 05/12/2031".into(), |_| "Lease of 06/12/2031".into()),
            (|_| "Rent $1,450.00".into(), |_| "Rent $9,450.00".into()),
            (|_| "4711-22".into(), |_| "4711-23".into()),
            (|_| "Fee 3".into(), |_| "Fee 4".into()),
            (|n| format!("Unit {} rent due", 100 + n), |n| format!("Unit {} rent due", 200 + n)),
            (|_| "Parking included".into(), |n| if n == 4 { "Clause".into() } else { "Parking included".into() }),
            (|_| "Lease".into(), |_| "LEASE".into()),
            (|_| "Parking included".into(), |n| ["Clause", "Parking included"][n % 2].into()),
            (|n| ["Parking included", "Clause"][n / 4 % 2].into(), |n| ["Parking included", "Clause"][n / 2 % 2].into()),
            (|n| ["Tenant pays repairs", "Landlord pays repairs"][n % 2].into(), |n| ["Landlord pays repairs", "Tenant pays repairs"][n % 2].into()),
            (|_| "Tenant pays\nLandlord".into(), |_| "Landlord\nTenant pays".into()),
        ];
        for (n, (from, to)) in heads.iter().enumerate() {
            let result = compare(&pages(&contract(from, &plain)), &pages(&contract(to, &plain)));
            assert!(result.edges_differ, "header {n} is silent: {result:?}");
        }
        let broken = compare(&pages(&["The Tenant may re-\nsign the lease."]), &pages(&["The Tenant may resign the lease."])).broken;
        assert_eq!(broken.into_iter().collect::<Vec<_>>(), ["re-sign"]);
    }

    /// Two contracts with nothing in common: an answer in bounded time and memory, nothing dropped.
    #[test]
    fn very_different_contracts_are_reported_whole() {
        let long = |tag: &str| (0..20_000).map(|i| format!("{tag}{i}")).collect::<Vec<_>>().join(" ");
        let (a, b) = (long("a"), long("b"));
        let started = std::time::Instant::now();
        let result = compare(&pages(&[&a]), &pages(&[&b]));
        assert!(result.coarse);
        assert_eq!((of(&result.changes[0], Op::Removed), of(&result.changes[0], Op::Added)), (a, b));
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn what_a_word_looks_like_counts_and_how_it_is_typed_does_not() {
        for (a, b) in [
            ("rent\u{2014}due now", "rent \u{2014} due now"),
            ("a term of 12-\n18 months and/\nor a fee", "a term of 12-18 months and/or a fee"),
            ("M\u{FC}ller \u{DC}ber", "Mu\u{308}ller U\u{308}ber"),
            ("one - two", "one \u{2014} two"),
        ] {
            assert_eq!(changes(&[a], &[b]), vec![], "{a} / {b}");
        }
        for (a, b) in [("\u{25CF} Yes \u{25CB} No", "\u{25CB} Yes \u{25CF} No"), ("M\u{FC}ller", "Muller"), ("12-\n18 months", "1218 months"), ("and/or", "and or")] {
            assert!(!changes(&[a], &[b]).is_empty(), "{a} / {b}");
        }
    }

    #[test]
    fn an_empty_side_is_all_removed_or_all_added() {
        assert_eq!(changes(&[], &[]), vec![]);
        assert_eq!(changes(&[""], &["1.1 New words."])[0].parts, vec![(Op::Added, "1.1 New words.".to_string())]);
        assert_eq!(changes(&["1.1 Old words."], &[])[0].page_a, Some(1));
    }

    /// Paragraph `i` of a made-up lease, and the same with one planted edit: a number, a "may" for a
    /// "shall", an added "not", other days, a dropped phrase or an added one.
    fn paragraph(i: usize) -> (String, String, [String; 2]) {
        let (amount, days, room) = (1000 + i * 37, 10 + i % 20, ["north", "south", "east", "west", "upper"][i % 5]);
        let end = ["subject to the building rules", "except on public holidays", "after signing the visitor log", "and shall leave the unit tidy"][i % 4];
        let text = format!(
            "{}.{} The Tenant shall pay {amount} dollars to the Landlord within {days} days of the {}th day of the month, and the Landlord may enter on {} hours notice to inspect unit {} with the {room} storage room, {end}.",
            1 + i / 10, 1 + i % 10, 1 + i % 28, 24 + i, 100 + i
        );
        let (old, new) = [
            (format!("{amount}"), format!("{}", amount + 13)),
            ("shall pay".into(), "may pay".into()),
            ("may enter".into(), "may not enter".into()),
            (format!("{days} days"), format!("{} days", days + 7)),
            (format!(" with the {room} storage room"), String::new()),
            ("the Landlord may".into(), "the Landlord or its agent may".into()),
        ][i % 6].clone();
        (text.clone(), text.replacen(&old, &new, 1), [old, new])
    }

    fn lay_out(paragraphs: &[String], width: usize, lines_per_page: usize, header: &str) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for p in paragraphs {
            lines.push(String::new());
            for w in p.split(' ') {
                if lines.last().unwrap().len() + w.len() >= width {
                    lines.push(String::new());
                }
                let line = lines.last_mut().unwrap();
                line.push_str(if line.is_empty() { "" } else { " " });
                line.push_str(w);
            }
        }
        let pages: Vec<&[String]> = lines.chunks(lines_per_page).collect();
        pages.iter().enumerate().map(|(n, p)| format!("{header}\n{}\nPage {} of {}", p.join("\n"), n + 1, pages.len())).collect()
    }

    /// Fifty planted edits in sixty paragraphs, with other line and page breaks and another header:
    /// exactly the fifty come out, in order.
    #[test]
    fn fifty_planted_edits_all_appear_in_order_and_nothing_else_does() {
        let cases: Vec<_> = (0..60).map(paragraph).collect();
        let a: Vec<String> = cases.iter().map(|c| c.0.clone()).collect();
        let b: Vec<String> = cases.iter().enumerate().map(|(i, c)| if i < 50 { c.1.clone() } else { c.0.clone() }).collect();
        let (pages_a, pages_b) = (lay_out(&a, 70, 40, "Example Lease (first draft)"), lay_out(&b, 52, 33, "Example Lease (second draft)"));
        assert_ne!(pages_a.len(), pages_b.len());
        let found = compare(&pages(&pages_a), &pages(&pages_b)).changes;
        assert_eq!(found.len(), 50, "{found:#?}");
        let side = |c: &Change, not: Op| c.parts.iter().filter(|p| p.0 != not).map(|p| p.1.as_str()).collect::<Vec<_>>().join(" ");
        let (flat_a, flat_b, mut at) = (a.join(" "), b.join(" "), 0);
        for (i, change) in found.iter().enumerate() {
            let (before, after) = (side(change, Op::Added), side(change, Op::Removed));
            let place = flat_a.find(&before).unwrap();
            assert!(place >= at && flat_b.contains(&after), "edit {i}: {change:?}");
            at = place;
            let [old, new] = &cases[i].2;
            assert!(before.contains(old.trim()) && after.contains(new.trim()), "edit {i}: {change:?}");
            assert!(change.parts.iter().filter(|p| p.0 != Op::Same).count() <= 3, "edit {i}: {change:?}");
        }
    }
}
