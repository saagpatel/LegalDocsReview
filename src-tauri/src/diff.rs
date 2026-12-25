//! Exact comparison of two contracts, word by word and in order, without a model.
//!
//! Line breaks and page breaks do not count, and neither does the shape of a quotation mark, a dash
//! or a ligature. Everything else does: a capital letter, a comma, a hyphen. Page numbers and lines
//! that run through the pages are left out and named in the answer. Whatever cannot be compared
//! word by word is reported whole. So nothing is ever skipped without a word.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::quote_match::{as_written, edge_lines, is_page_number, loosely, PageText};

/// Two edits with at most this many equal words between them are one change.
const MERGE_GAP: usize = 3;
/// Equal words shown on each side of a change.
const CONTEXT: usize = 8;
/// This many words in a row that stand exactly once in both contracts hold them together.
const ANCHOR: usize = 5;
/// Beyond this many edits a stretch is reported as one change instead of word by word.
const MAX_EDITS: usize = 3000;

/// A passage this long that is gone in one place and new in another was moved.
const MOVED_WORDS: usize = 8;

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
    /// The same words stand in another place in the other contract.
    pub moved: bool,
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
    /// Words that count as the same although a hyphen at a line end, or a hidden one, is in doubt: how
    /// they look with it ("re-sign"), both when they differ in that ("re-signed / resign-ed").
    /// First (`false`) those where it may well belong: "re-sign", or a word written so elsewhere.
    pub broken: BTreeSet<(bool, String)>,
}

struct Word {
    text: String,
    /// What the alignment goes by: without case and hyphens.
    key: String,
    page: u32,
    /// The word as it is written, without any hyphen.
    letters: String,
    /// Every hyphen, with the number of letters before it.
    hyphens: Vec<(usize, Hyphen)>,
    /// How the word looks with all its hyphens.
    hyphened: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Hyphen {
    Sure,
    /// It stands at a line end, where it may only break the word.
    LineEnd,
    /// The file has a hidden one inside a line. Some fonts show it, others do not.
    Hidden,
}

/// `rest` is what follows after a doubtful hyphen at a line end.
fn word(start: &str, page: u32, rest: Option<&str>) -> Word {
    let (mut letters, mut before, mut hyphens) = (String::new(), 0, vec![]);
    for (half, part) in [Some(start), rest].into_iter().flatten().enumerate() {
        for (n, piece) in part.split(HIDDEN_HYPHEN).enumerate() {
            if half + n > 0 {
                hyphens.push((before, if n > 0 { Hyphen::Hidden } else { Hyphen::LineEnd }));
            }
            for c in as_written(piece).chars() {
                if c == '-' {
                    hyphens.push((before, Hyphen::Sure));
                } else {
                    letters.push(c);
                    before += 1;
                }
            }
        }
    }
    let whole = rest.map_or(start.to_string(), |rest| format!("{start}-{rest}"));
    let hyphened = whole.replace(HIDDEN_HYPHEN, "-");
    Word { key: loosely(&hyphened), text: whole.replace(HIDDEN_HYPHEN, ""), page, letters, hyphens, hyphened }
}

/// Equal when the letters are, and when each place can have as many hyphens in one as in the other:
/// at least the sure ones, at most the doubtful ones on top.
fn same(a: &Word, b: &Word) -> bool {
    // For each place the sure hyphens of a word and all of them, first in `a`, then in `b`.
    let mut places: BTreeMap<usize, [(usize, usize); 2]> = BTreeMap::new();
    for (side, word) in [a, b].into_iter().enumerate() {
        for (place, kind) in &word.hyphens {
            let (sure, all) = &mut places.entry(*place).or_default()[side];
            *sure += usize::from(*kind == Hyphen::Sure);
            *all += 1;
        }
    }
    a.letters == b.letters && places.values().all(|[(least_a, most_a), (least_b, most_b)]| least_a <= most_b && least_b <= most_a)
}

/// The words of a line. A long dash stands on its own, with or without spaces around it. A hidden
/// hyphen counts as a hyphen or a minus unless letters stand on both sides: "12-18" is never "1218".
fn split(line: &str) -> Vec<String> {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let in_a_word = out.ends_with(char::is_alphabetic) && chars.peek().is_some_and(|n| n.is_alphabetic());
        out.push(if c == HIDDEN_HYPHEN && !in_a_word { '-' } else { c });
    }
    out.replace('\u{2014}', " \u{2014} ").split_whitespace().map(str::to_string).collect()
}

/// The soft hyphen. Most programs show it only at a line end, but some fonts use it for "-".
const HIDDEN_HYPHEN: char = '\u{00AD}';
const HYPHENS: [char; 2] = ['-', '\u{2010}'];

/// How two words that count as the same look with their hyphens, when these are not the same ones for
/// sure. First `false` when a hyphen may well belong to its word.
fn doubt(a: &Word, b: &Word, written: &HashSet<String>) -> Option<(bool, String)> {
    if a.hyphens == b.hyphens {
        return None;
    }
    let mut words: Vec<&Word> = [a, b].into_iter().filter(|w| w.hyphens.iter().any(|(_, kind)| *kind != Hyphen::Sure)).collect();
    words.dedup_by_key(|w| as_written(&w.hyphened));
    let may_belong = [a, b].iter().any(|w| w.hyphens.iter().any(|(_, kind)| *kind == Hyphen::Hidden))
        || words.iter().any(|w| {
            let start = w.hyphened.to_lowercase();
            ["re-", "un-", "co-", "non-", "pre-", "de-"].iter().any(|p| start.starts_with(p)) || written.contains(&as_written(&w.hyphened))
        });
    Some((!may_belong, words.iter().map(|w| w.hyphened.as_str()).collect::<Vec<_>>().join(" / ")))
}

/// True for a word at a line end that may go on in the next line: "main-", "and/", "12-".
fn may_go_on(word: &str) -> bool {
    word.chars().count() > 1 && (word.ends_with(HYPHENS) || word.ends_with('/'))
}

/// Every word that stands somewhere unbroken.
fn written_words(pages: &[PageText]) -> Vec<String> {
    let of_line = |line: &str| {
        let mut words = split(line);
        words.pop_if(|w| may_go_on(w));
        words
    };
    pages.iter().flat_map(|p| p.text.split('\n')).flat_map(of_line).map(|w| as_written(&w)).collect()
}

/// The words of a contract, and what was left out. `written` holds the words of both contracts, to
/// tell a word broken at a line end from one that ends in a hyphen ("pre- and post-").
fn read_words(pages: &[PageText], written: &HashSet<String>) -> (Vec<Word>, Read) {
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
                // Only the last hyphen may be there for the line end.
                let bare = head.strip_suffix(HYPHENS).unwrap_or(&head);
                let before = bare.trim_end_matches(HYPHENS);
                let in_a_word = before.ends_with(char::is_alphabetic) && next.starts_with(char::is_alphabetic);
                let goes_on = in_a_word || head.ends_with('/') || (before.ends_with(char::is_numeric) && next.starts_with(char::is_numeric));
                let known = |w: &str| written.contains(&as_written(w));
                let whole = format!("{bare}{next}");
                if goes_on && (known(&whole) || known(&format!("{head}{next}")) || !known(&head)) {
                    let mut joined = if in_a_word { word(bare, from, Some(next)) } else { word(&format!("{head}{next}"), from, None) };
                    if in_a_word && known(&whole) {
                        joined.text = whole.replace(HIDDEN_HYPHEN, "");
                    }
                    words.push(joined);
                    line.remove(0);
                } else {
                    words.push(word(&head, from, None));
                }
            }
            if line.last().is_some_and(|w| may_go_on(w)) {
                open = line.pop().map(|w| (w, page.page));
            }
            words.extend(line.iter().map(|w| word(w, page.page, None)));
        }
        read.letters.push(letters);
        read.running.push(running);
    }
    words.extend(open.map(|(w, page)| word(&w, page, None)));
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

/// Where the contracts surely run alongside each other: passages of `ANCHOR` words that stand once in
/// each, in the longest order that both share. Gives pairs of word positions.
fn anchors(a: &[Word], b: &[Word]) -> Vec<(usize, usize)> {
    fn once(words: &[Word]) -> HashMap<String, Option<usize>> {
        let mut at = HashMap::new();
        for (i, w) in words.windows(ANCHOR).enumerate() {
            let passage = w.iter().map(|w| w.key.as_str()).collect::<Vec<_>>().join(" ");
            at.entry(passage).and_modify(|p| *p = None).or_insert(Some(i));
        }
        at
    }
    let in_b = once(b);
    let mut pairs: Vec<(usize, usize)> = once(a).into_iter().filter_map(|(passage, i)| Some((i?, (*in_b.get(&passage)?)?))).collect();
    pairs.sort_unstable();
    // Longest increasing run of positions in b: the last pair of the best run of each length, and
    // for every pair the one before it.
    let mut best: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (n, pair) in pairs.iter().enumerate() {
        let length = best.partition_point(|&m| pairs[m].1 < pair.1);
        before.push(length.checked_sub(1).map(|l| best[l]));
        best.splice(length..(length + 1).min(best.len()), [n]);
    }
    let mut chain: Vec<(usize, usize)> = std::iter::successors(best.last().copied(), |&n| before[n]).map(|n| pairs[n]).collect();
    chain.reverse();
    chain
}

/// The whole script: anchored words are kept, and what lies between them is compared word by word.
fn full_script(a: &[Word], b: &[Word]) -> (Vec<Edit>, bool) {
    let (mut script, mut coarse) = (Vec::new(), false);
    let (mut i, mut j) = (0, 0);
    for (x, y) in anchors(a, b).into_iter().chain([(a.len(), b.len())]) {
        if x < i || y < j {
            continue;
        }
        let (part, too_much) = word_script(&a[i..x], &b[j..y]);
        script.extend(part);
        coarse |= too_much;
        if x < a.len() && y < b.len() {
            script.push(Edit::Keep);
        }
        (i, j) = (x + 1, y + 1);
    }
    (script, coarse)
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
    let written: HashSet<String> = written_words(pages_a).into_iter().chain(written_words(pages_b)).collect();
    let ((a, read_a), (b, read_b)) = (read_words(pages_a, &written), read_words(pages_b, &written));
    let (script, coarse) = full_script(&a, &b);

    let mut broken = BTreeSet::new();
    let mut runs: Vec<Run> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for step in script {
        // The alignment ignores case and hyphens. A pair that differs in them is a change after all.
        let kept = step == Edit::Keep && same(&a[i], &b[j]);
        let (di, dj) = (usize::from(step != Edit::Ins), usize::from(step != Edit::Del));
        if kept {
            broken.extend(doubt(&a[i], &b[j], &written));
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

    // How often each passage is gone, less how often it is new. At 0 it stands in as many places as
    // before, so it was moved. If a copy is gone or came on top, none of them is called moved.
    let sides = |r: &Run| [text(&a[r.a0..r.a1]), text(&b[r.b0..r.b1])];
    let mut balance: HashMap<String, i64> = HashMap::new();
    for [gone, new] in runs.iter().map(sides) {
        *balance.entry(gone).or_default() += 1;
        *balance.entry(new).or_default() -= 1;
    }
    let moved = |r: &Run| sides(r).iter().all(|s| s.is_empty() || (s.split(' ').count() >= MOVED_WORDS && balance[s] == 0));

    // A moved passage is not compared word by word, but a hyphen may be as doubtful in it.
    let mut new_places: HashMap<String, Vec<&Run>> = HashMap::new();
    for run in runs.iter().filter(|run| run.b1 > run.b0 && moved(run)) {
        new_places.entry(text(&b[run.b0..run.b1])).or_default().push(run);
    }
    for run in runs.iter().filter(|run| run.a1 > run.a0 && moved(run)) {
        for new in new_places.get(&text(&a[run.a0..run.a1])).into_iter().flatten() {
            broken.extend(a[run.a0..run.a1].iter().zip(&b[new.b0..new.b1]).filter_map(|(x, y)| doubt(x, y, &written)));
        }
    }

    // A moved passage is a change of its own, so that its mark never stands on another edit.
    let mut groups: Vec<Vec<Run>> = Vec::new();
    for run in runs {
        match groups.last_mut() {
            Some(g) if run.a0 - g[g.len() - 1].a1 <= MERGE_GAP && !moved(&run) && !moved(&g[g.len() - 1]) => g.push(run),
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
        changes.push(Change { parts, page_a: page(&a, first.a0, last.a1), page_b: page(&b, first.b0, last.b1), moved: moved(&first) });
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

    /// A hyphen at a line end is in doubt, but no other hyphen of the same word is.
    #[test]
    fn a_word_broken_at_a_line_end_is_the_same_only_if_one_form_matches() {
        for (a, b) in [
            ("a 1-5-year-\nterm", "a 15-year-\nterm"),
            ("a 1-5-year-\nterm", "a 15-year-term"),
            ("a 1-5-year-\nterm", "a 15-yearterm"),
            ("12\u{AD}18 months", "1218 months"),
            ("12\u{AD}\n18 months", "1218 months"),
            ("minus \u{AD}5 percent", "minus 5 percent"),
            ("from $5\u{AD}$10", "from $5$10"),
            ("from 5%\u{AD}10% now", "from 5%10% now"),
            ("12--\n5 percent", "12-5 percent"),
            ("re--\nsign it", "resign it"),
            ("sub\u{AD}les\u{AD}see", "sub-le-ssee"),
        ] {
            assert_eq!((changes(&[a], &[b]).len(), changes(&[b], &[a]).len()), (1, 1), "{a:?} / {b:?}");
        }
        for (a, b) in [("a 1-5-year-\nterm", "a 1-5-year-term"), ("a 1-5-year-\nterm", "a 1-5-yearterm"), ("12\u{AD}18 months", "12-18 months"), ("12--\n5 percent", "12--5 percent")] {
            assert_eq!((changes(&[a], &[b]), changes(&[b], &[a])), (vec![], vec![]), "{a:?} / {b:?}");
        }
    }

    #[test]
    fn a_doubtful_hyphen_is_named_inside_a_line_and_in_a_moved_clause() {
        let named = |a: &str, b: &str| compare(&pages(&[a]), &pages(&[b])).broken.into_iter().map(|(_, word)| word).collect::<Vec<_>>();
        assert_eq!(named("They may re\u{AD}sign it.", "They may resign it."), ["re-sign"]);
        assert_eq!(named("They may re\u{AD}sign it.", "They may re-sign it."), ["re-sign"]);
        assert_eq!(named("They may re\u{AD}sign it.", "They may re-\nsign it."), ["re-sign"]);
        assert_eq!(named("They may re-\nsign it.", "They may re-\nsign it."), [""; 0]);
        for (a, b) in [("They re-\nsigned it.", "They resign-\ned it."), ("They re\u{AD}signed it.", "They resign\u{AD}ed it.")] {
            assert_eq!(changes(&[a], &[b]), vec![]);
            assert_eq!((named(a, b), named(b, a)), (vec!["re-signed / resign-ed".to_string()], vec!["resign-ed / re-signed".to_string()]), "{a:?}");
        }
        // Each hyphen is in doubt for itself, and where the doubt is counts too.
        for (a, b, words) in [("They re\u{AD}sign-ed it.", "They re-sign\u{AD}ed it.", "re-sign-ed"), ("The sub\u{AD}les\u{AD}see pays.", "The sub-lessee pays.", "sub-les-see")] {
            assert_eq!((changes(&[a], &[b]), changes(&[b], &[a])), (vec![], vec![]), "{a:?}");
            assert_eq!((named(a, b), named(b, a)), (vec![words.to_string()], vec![words.to_string()]), "{a:?}");
        }
        let inside = compare(&pages(&["Any ten\u{AD}ant pays."]), &pages(&["Any tenant pays."])).broken;
        assert_eq!(inside.into_iter().collect::<Vec<_>>(), [(false, "ten-ant".into())], "never \"probably only broken\" inside a line");
        let (y, z) = ("1.2 The Landlord keeps the roof and the pipes in repair.", "1.3 Notices are sent in writing.");
        let (whole, cut) = ("1.1 The Tenant may resign this lease on the first day.", "1.1 The Tenant may re-\nsign this lease on the first day.");
        let (a, b) = ([cut, y, z].join("\n"), [y, z, whole].join("\n"));
        let result = compare(&pages(&[&a]), &pages(&[&b]));
        assert!(result.changes.len() == 2 && result.changes.iter().all(|c| c.moved), "{:?}", result.changes);
        assert_eq!(named(&a, &b), ["re-sign"]);
        assert_eq!(named(&b, &a), ["re-sign"]);
    }

    #[test]
    fn a_word_with_very_many_hyphens_takes_no_long_time() {
        let long = "a-".repeat(400_000) + "a";
        let started = std::time::Instant::now();
        assert_eq!(changes(&[&long], &[&long]), vec![]);
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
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
        let broken = compare(&pages(&["Any ten-\nant may re-\nsign the well-\nkept lease."]), &pages(&["Any tenant may resign the wellkept lease. A well-kept one."])).broken;
        assert_eq!(broken.into_iter().collect::<Vec<_>>(), [(false, "re-sign".into()), (false, "well-kept".into()), (true, "ten-ant".into())]);
    }

    /// A small change early on and a long exhibit at the end: two changes, not one that strikes
    /// everything through. The page of each is the page it is on.
    #[test]
    fn a_long_addition_does_not_swallow_a_small_change() {
        let page = |tag: &str| (0..900).map(|i| format!("{tag}{i}")).collect::<Vec<_>>().join(" ");
        let a = [page("one"), format!("{} The Tenant shall not sublease the flat. {}", page("two"), page("three"))];
        let mut b = vec![a[0].clone(), a[1].replace("shall not", "shall")];
        b.extend((0..9).map(|i| page(&format!("exhibit{i}x"))));
        let result = compare(&pages(&a), &pages(&b));
        assert!(!result.coarse);
        assert_eq!(result.changes.len(), 2);
        assert_eq!((of(&result.changes[0], Op::Removed), result.changes[0].page_a, result.changes[0].page_b), ("not".into(), Some(2), Some(2)));
        assert_eq!((of(&result.changes[1], Op::Added).split(' ').count(), result.changes[1].page_b), (8100, Some(3)));
    }

    #[test]
    fn a_moved_paragraph_is_shown_twice_and_called_moved() {
        let (x, y, z) = ("1.1 The Tenant pays the rent on the first day.", "1.2 The Landlord keeps the roof and the pipes in repair.", "1.3 Notices are sent in writing.");
        let found = changes(&[&[x, y, z].join("\n")], &[&[y, z, x].join("\n")]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|c| c.moved));
        assert!(!changes(&[x], &[y])[0].moved);

        // A clause changed right behind the moved one, or right before it, has a card without the mark.
        let (long, short) = ("8.9 It may not end early.", "8.9 It may end early.");
        for (a, b) in [([x, long, y, z], [short, y, z, x]), ([long, x, y, z], [short, y, z, x])] {
            let found = changes(&[&a.join("\n")], &[&b.join("\n")]);
            let not = found.iter().find(|c| of(c, Op::Removed) == "not").unwrap();
            assert!(!not.moved && found.iter().filter(|c| c.moved).count() == 2, "{found:?}");
        }
        // Two copies in one contract and one in the other: a copy is gone or new, whichever it was.
        let (two, one) = ([x, y, x, z].join("\n"), [y, z, x].join("\n"));
        for found in [changes(&[&two], &[&one]), changes(&[&one], &[&two])] {
            assert!(!found.is_empty() && found.iter().all(|c| !c.moved), "{found:?}");
        }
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
            ("pre-\nand post-lease costs", "pre- and post-lease costs"),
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

    #[test]
    fn the_script_is_as_short_as_a_slow_reference_says_and_rebuilds_both_sides() {
        let mut seed = 12345u64;
        let mut random = |below: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % below
        };
        for _ in 0..500 {
            let a: Vec<u64> = (0..random(14)).map(|_| random(4)).collect();
            let b: Vec<u64> = (0..random(14)).map(|_| random(4)).collect();
            let mut common = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for i in 0..a.len() {
                for j in 0..b.len() {
                    common[i + 1][j + 1] = if a[i] == b[j] { common[i][j] + 1 } else { common[i][j + 1].max(common[i + 1][j]) };
                }
            }
            let script = shortest_script(&a, &b, 100).unwrap();
            let edits = script.iter().filter(|e| **e != Edit::Keep).count();
            assert_eq!(edits, a.len() + b.len() - 2 * common[a.len()][b.len()], "{a:?} {b:?}");
            let (mut i, mut j) = (0, 0);
            for e in script {
                assert!(e != Edit::Keep || a[i] == b[j]);
                i += usize::from(e != Edit::Ins);
                j += usize::from(e != Edit::Del);
            }
            assert_eq!((i, j), (a.len(), b.len()));
        }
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
