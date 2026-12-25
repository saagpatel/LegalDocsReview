//! Exact comparison of two contracts, word by word, with no model.
//!
//! Steps:
//! 1. Drop lines that repeat at the top or bottom of at least 60 percent of a document's pages
//!    (running headers and footers) and bare page numbers.
//! 2. Turn each document into one stream of words, joining words hyphenated at a line end. Line
//!    breaks do not matter, so a reflowed contract shows no changes.
//! 3. Run a Myers diff over the words and group nearby edits into changes.
//!
//! Words are compared after the same folding the quote matcher uses (case, curly quotes,
//! ligatures), so only real edits show up.

use crate::quote_match::normalize;

/// One page of a contract. `page` 0 means the page number is not known.
#[derive(Debug, Clone)]
pub struct DiffPage {
    pub page: u32,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Equal,
    Delete,
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub op: Op,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Replaced,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    /// Word-level view: context words, deleted words, inserted words, in order.
    pub segments: Vec<Segment>,
    /// The changed words as they read in each document, with a little context.
    pub text_a: String,
    pub text_b: String,
    /// Page where the change starts in each document; 0 or `None` when absent or unpaged.
    pub page_a: Option<u32>,
    pub page_b: Option<u32>,
    /// The paragraph the change sits in, for each side (cut to 120 words). This is what a model
    /// is shown when asked to explain the change.
    pub passage_a: String,
    pub passage_b: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffResult {
    pub changes: Vec<Change>,
    /// Lines dropped as running headers, footers and page numbers, per document.
    pub stripped_a: Vec<String>,
    pub stripped_b: Vec<String>,
}

/// Words that must be equal on both sides before two edits are kept apart.
const MERGE_GAP: usize = 3;
/// Words of context shown on each side of a change.
const CONTEXT: usize = 4;
/// Most edits the exact diff will work through. Beyond this the contracts are too different.
const MAX_EDIT_DISTANCE: usize = 3000;
const PASSAGE_WORDS: usize = 120;

#[derive(Debug, Clone)]
struct Tok {
    raw: String,
    key: String,
    page: u32,
    para: usize,
}

// ---- headers and footers ------------------------------------------------------------------

fn is_page_number_line(line: &str) -> bool {
    let l = line.trim().to_lowercase();
    let l = l.trim_matches(|c: char| c == '-' || c == '–' || c == '—' || c == '|' || c.is_whitespace());
    let l = l.strip_prefix("page").map(str::trim).unwrap_or(l);
    let mut parts = l.split(|c: char| c.is_whitespace() || c == '/').filter(|p| !p.is_empty());
    let first = parts.next();
    let ok_num = |s: &str| !s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit());
    match first {
        Some(f) if ok_num(f) => {
            let rest: Vec<&str> = parts.collect();
            rest.is_empty() || (rest.len() == 2 && rest[0] == "of" && ok_num(rest[1])) || (rest.len() == 1 && ok_num(rest[0]))
        }
        _ => false,
    }
}

/// Key for "is this the same running header?". Short lines ignore digits, so "Page 3 of 40" and
/// "Page 4 of 40" match. A long line must repeat exactly: body text is not a header.
fn repeat_key(line: &str) -> String {
    let folded = normalize(line);
    if folded.split_whitespace().count() > 10 {
        return folded;
    }
    folded.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()
}

/// Lines of each page after dropping running headers, footers and page numbers.
fn strip_repeats(pages: &[DiffPage]) -> (Vec<Vec<String>>, Vec<String>) {
    let lines: Vec<Vec<String>> = pages
        .iter()
        .map(|p| p.text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .collect();
    let n = pages.len();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if n >= 2 {
        for page in &lines {
            let mut seen: Vec<String> = Vec::new();
            let len = page.len();
            for (i, l) in page.iter().enumerate() {
                if i < 3 || i + 3 >= len {
                    let k = repeat_key(l);
                    if !seen.contains(&k) {
                        seen.push(k);
                    }
                }
            }
            for k in seen {
                *counts.entry(k).or_insert(0) += 1;
            }
        }
    }
    let need = (n as f64 * 0.6).ceil() as usize;
    let mut stripped: Vec<String> = Vec::new();
    let kept = lines
        .into_iter()
        .map(|page| {
            let len = page.len();
            page.into_iter()
                .enumerate()
                .filter(|(i, l)| {
                    let edge = *i < 3 || i + 3 >= len;
                    // A line that opens a numbered paragraph is body text, never a running header.
                    let repeated = n >= 2
                        && !(starts_paragraph(l) && !l.to_lowercase().starts_with("section") && !l.to_lowercase().starts_with("article"))
                        && counts.get(&repeat_key(l)).copied().unwrap_or(0) >= need;
                    let drop = edge && (is_page_number_line(l) || repeated);
                    if drop && !stripped.contains(l) {
                        stripped.push(l.clone());
                    }
                    !drop
                })
                .map(|(_, l)| l)
                .collect()
        })
        .collect();
    (kept, stripped)
}

// ---- words --------------------------------------------------------------------------------

/// A line that opens a numbered or lettered paragraph: "5.2 Rent", "(a) The", "Section 4".
fn starts_paragraph(line: &str) -> bool {
    let mut it = line.split_whitespace();
    let Some(first) = it.next() else { return false };
    if it.next().is_none() {
        return false;
    }
    let f = first.to_lowercase();
    if f == "section" || f == "article" {
        return true;
    }
    let core = f.trim_end_matches(['.', ')']);
    // "5.2", "5." or "5)" open a paragraph; a bare "5" is just a number that landed at a line start.
    let marked = f.contains('.') || f.ends_with(')');
    let numbered = marked && !core.is_empty() && core.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) && f.len() <= 8;
    let bracketed = f.starts_with('(') && f.ends_with(')') && f.len() <= 5;
    numbered || bracketed
}

fn tokenize(pages: &[DiffPage], lines: &[Vec<String>]) -> Vec<Tok> {
    let mut toks: Vec<Tok> = Vec::new();
    let mut para = 0usize;
    let mut carry: Option<(String, u32)> = None; // word ending in a line-end hyphen
    for (pi, page) in lines.iter().enumerate() {
        for line in page {
            if starts_paragraph(line) && carry.is_none() {
                para += 1;
            }
            let mut words: Vec<&str> = line.split_whitespace().collect();
            if let Some((head, pg)) = carry.take() {
                if let Some(first) = words.first().copied() {
                    if first.chars().next().is_some_and(|c| c.is_alphabetic()) {
                        let joined = format!("{head}{first}");
                        toks.push(mk(joined, pg, para));
                        words.remove(0);
                    } else {
                        toks.push(mk(format!("{head}-"), pg, para));
                    }
                }
            }
            let last = words.len();
            for (wi, w) in words.iter().enumerate() {
                if wi + 1 == last && w.ends_with('-') && w.len() > 1 && w[..w.len() - 1].chars().last().is_some_and(|c| c.is_alphabetic()) {
                    carry = Some((w[..w.len() - 1].to_string(), pages[pi].page));
                } else {
                    toks.push(mk(w.to_string(), pages[pi].page, para));
                }
            }
        }
    }
    if let Some((head, pg)) = carry {
        toks.push(mk(format!("{head}-"), pg, para));
    }
    toks
}

fn mk(raw: String, page: u32, para: usize) -> Tok {
    let key = normalize(&raw);
    Tok { raw, key, page, para }
}

// ---- Myers ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Keep,
    Del,
    Ins,
}

/// Shortest edit script between two id sequences, or `None` past `max_d` edits.
fn myers(a: &[u32], b: &[u32], max_d: usize) -> Option<Vec<Edit>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m) as usize;
    let limit = max.min(max_d);
    let off = limit as isize + 1;
    let mut v = vec![0isize; 2 * limit + 3];
    // For each round, the frontier as it stood before the round, diagonals -d..=d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'outer: for d in 0..=limit as isize {
        trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let idx = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) { v[idx + 1] } else { v[idx - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                found = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }
    let d_final = found?;
    let mut edits: Vec<Edit> = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..=d_final).rev() {
        if d == 0 {
            // Round zero is only the opening run of equal words.
            while x > 0 && y > 0 {
                edits.push(Edit::Keep);
                x -= 1;
                y -= 1;
            }
            break;
        }
        let snap = &trace[d as usize];
        let at = |k: isize| snap[(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            edits.push(Edit::Keep);
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            edits.push(if x == prev_x { Edit::Ins } else { Edit::Del });
        }
        x = prev_x;
        y = prev_y;
    }
    edits.reverse();
    Some(edits)
}

/// Word-level script for two token ranges.
fn word_script(a: &[Tok], b: &[Tok]) -> Result<Vec<Edit>, String> {
    // Trim the common start and end first: most of a copied contract is equal.
    let mut lo = 0;
    while lo < a.len() && lo < b.len() && a[lo].key == b[lo].key {
        lo += 1;
    }
    let (mut ea, mut eb) = (a.len(), b.len());
    while ea > lo && eb > lo && a[ea - 1].key == b[eb - 1].key {
        ea -= 1;
        eb -= 1;
    }
    let mut ids: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut id_of = |k: &str| -> u32 {
        let next = ids.len() as u32;
        *ids.entry(k.to_string()).or_insert(next)
    };
    let ia: Vec<u32> = a[lo..ea].iter().map(|t| id_of(&t.key)).collect();
    let ib: Vec<u32> = b[lo..eb].iter().map(|t| id_of(&t.key)).collect();
    let middle = myers(&ia, &ib, MAX_EDIT_DISTANCE)
        .ok_or_else(|| "These documents are too different to compare word by word.".to_string())?;
    let mut out = vec![Edit::Keep; lo];
    out.extend(middle);
    out.extend(std::iter::repeat_n(Edit::Keep, a.len() - ea));
    Ok(out)
}

/// Contiguous token ranges that share a paragraph number.
fn paragraphs(toks: &[Tok]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=toks.len() {
        if i == toks.len() || toks[i].para != toks[start].para {
            if i > start {
                out.push((start, i));
            }
            start = i;
        }
    }
    out
}

/// Paragraphs are matched first, so a change inside one paragraph cannot pull words in from its
/// neighbours. Paragraphs that differ are then compared word by word.
fn diff_words(a: &[Tok], b: &[Tok]) -> Result<Vec<Edit>, String> {
    let (pa, pb) = (paragraphs(a), paragraphs(b));
    let mut ids: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut key = |toks: &[Tok], r: (usize, usize)| -> u32 {
        let k = toks[r.0..r.1].iter().map(|t| t.key.as_str()).collect::<Vec<_>>().join(" ");
        let next = ids.len() as u32;
        *ids.entry(k).or_insert(next)
    };
    let ka: Vec<u32> = pa.iter().map(|r| key(a, *r)).collect();
    let kb: Vec<u32> = pb.iter().map(|r| key(b, *r)).collect();
    let script = myers(&ka, &kb, MAX_EDIT_DISTANCE)
        .ok_or_else(|| "These documents are too different to compare word by word.".to_string())?;

    let mut out: Vec<Edit> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    let mut block: Option<(usize, usize, usize, usize)> = None; // paragraph ranges a0..a1, b0..b1
    let flush = |out: &mut Vec<Edit>, block: &mut Option<(usize, usize, usize, usize)>| -> Result<(), String> {
        if let Some((a0, a1, b0, b1)) = block.take() {
            let ta0 = if a0 < pa.len() { pa[a0].0 } else { a.len() };
            let ta1 = if a1 > a0 { pa[a1 - 1].1 } else { ta0 };
            let tb0 = if b0 < pb.len() { pb[b0].0 } else { b.len() };
            let tb1 = if b1 > b0 { pb[b1 - 1].1 } else { tb0 };
            out.extend(word_script(&a[ta0..ta1], &b[tb0..tb1])?);
        }
        Ok(())
    };
    for e in script {
        match e {
            Edit::Keep => {
                flush(&mut out, &mut block)?;
                out.extend(std::iter::repeat_n(Edit::Keep, pa[i].1 - pa[i].0));
                i += 1;
                j += 1;
            }
            Edit::Del => {
                let blk = block.get_or_insert((i, i, j, j));
                i += 1;
                blk.1 = i;
            }
            Edit::Ins => {
                let blk = block.get_or_insert((i, i, j, j));
                j += 1;
                blk.3 = j;
            }
        }
    }
    flush(&mut out, &mut block)?;
    Ok(out)
}

// ---- grouping ---------------------------------------------------------------------------------

fn words(toks: &[Tok]) -> String {
    toks.iter().map(|t| t.raw.as_str()).collect::<Vec<_>>().join(" ")
}

fn passage(toks: &[Tok], para: usize, around: usize) -> String {
    let in_para: Vec<&Tok> = toks.iter().filter(|t| t.para == para).collect();
    if in_para.is_empty() {
        return String::new();
    }
    if in_para.len() <= PASSAGE_WORDS {
        return in_para.iter().map(|t| t.raw.as_str()).collect::<Vec<_>>().join(" ");
    }
    // Long paragraph: a window around the change.
    let pos = toks.iter().position(|t| t.para == para).unwrap_or(0);
    let centre = around.saturating_sub(pos).min(in_para.len() - 1);
    let start = centre.saturating_sub(PASSAGE_WORDS / 2);
    let end = (start + PASSAGE_WORDS).min(in_para.len());
    in_para[start..end].iter().map(|t| t.raw.as_str()).collect::<Vec<_>>().join(" ")
}

pub fn diff_documents(a: &[DiffPage], b: &[DiffPage]) -> Result<DiffResult, String> {
    let (lines_a, stripped_a) = strip_repeats(a);
    let (lines_b, stripped_b) = strip_repeats(b);
    let ta = tokenize(a, &lines_a);
    let tb = tokenize(b, &lines_b);
    let edits = diff_words(&ta, &tb)?;

    // Runs of changes: the script range and the word positions where each starts and ends.
    struct Run {
        e0: usize,
        e1: usize,
        a0: usize,
        a1: usize,
        b0: usize,
        b1: usize,
    }
    let mut runs: Vec<Run> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    let mut open: Option<Run> = None;
    for (idx, e) in edits.iter().enumerate() {
        match e {
            Edit::Keep => {
                if let Some(r) = open.take() {
                    runs.push(r);
                }
                i += 1;
                j += 1;
            }
            Edit::Del => {
                let r = open.get_or_insert(Run { e0: idx, e1: idx, a0: i, a1: i, b0: j, b1: j });
                i += 1;
                r.a1 = i;
                r.e1 = idx + 1;
            }
            Edit::Ins => {
                let r = open.get_or_insert(Run { e0: idx, e1: idx, a0: i, a1: i, b0: j, b1: j });
                j += 1;
                r.b1 = j;
                r.e1 = idx + 1;
            }
        }
    }
    if let Some(r) = open.take() {
        runs.push(r);
    }

    // Merge runs that are only a few equal words apart.
    let mut groups: Vec<Run> = Vec::new();
    for r in runs {
        match groups.last_mut() {
            Some(g) if r.a0 - g.a1 <= MERGE_GAP => {
                g.e1 = r.e1;
                g.a1 = r.a1;
                g.b1 = r.b1;
            }
            _ => groups.push(r),
        }
    }

    let mut changes = Vec::new();
    for g in groups {
        let pre = CONTEXT.min(g.a0).min(g.b0);
        let post = CONTEXT.min(ta.len() - g.a1).min(tb.len() - g.b1);
        let mut segments: Vec<Segment> = Vec::new();
        if pre > 0 {
            segments.push(Segment { op: Op::Equal, text: words(&ta[g.a0 - pre..g.a0]) });
        }
        let (mut x, mut y) = (g.a0, g.b0);
        let (mut keep, mut del, mut ins): (Vec<Tok>, Vec<Tok>, Vec<Tok>) = (Vec::new(), Vec::new(), Vec::new());
        fn flush(segments: &mut Vec<Segment>, keep: &mut Vec<Tok>, del: &mut Vec<Tok>, ins: &mut Vec<Tok>) {
            for (op, buf) in [(Op::Equal, keep), (Op::Delete, del), (Op::Insert, ins)] {
                if !buf.is_empty() {
                    segments.push(Segment { op, text: words(buf) });
                    buf.clear();
                }
            }
        }
        for e in &edits[g.e0..g.e1] {
            match e {
                Edit::Keep => {
                    flush(&mut segments, &mut Vec::new(), &mut del, &mut ins);
                    keep.push(ta[x].clone());
                    x += 1;
                    y += 1;
                }
                Edit::Del => {
                    flush(&mut segments, &mut keep, &mut Vec::new(), &mut Vec::new());
                    del.push(ta[x].clone());
                    x += 1;
                }
                Edit::Ins => {
                    flush(&mut segments, &mut keep, &mut Vec::new(), &mut Vec::new());
                    ins.push(tb[y].clone());
                    y += 1;
                }
            }
        }
        flush(&mut segments, &mut keep, &mut del, &mut ins);
        if post > 0 {
            segments.push(Segment { op: Op::Equal, text: words(&ta[g.a1..g.a1 + post]) });
        }

        let kind = match (g.a1 > g.a0, g.b1 > g.b0) {
            (true, true) => ChangeKind::Replaced,
            (true, false) => ChangeKind::Removed,
            _ => ChangeKind::Added,
        };
        let page_of = |toks: &[Tok], at: usize| -> Option<u32> {
            let p = toks.get(at.min(toks.len().saturating_sub(1)))?.page;
            (p > 0).then_some(p)
        };
        // A side with no words in this change sits just after the word before it.
        let para_of = |toks: &[Tok], at: usize, has: bool| {
            let i = if has { at } else { at.saturating_sub(1) };
            toks.get(i.min(toks.len().saturating_sub(1))).map(|t| t.para)
        };
        changes.push(Change {
            kind,
            segments,
            text_a: words(&ta[g.a0 - pre..g.a1 + post]),
            text_b: words(&tb[g.b0 - pre..g.b1 + post]),
            page_a: if g.a1 > g.a0 || !ta.is_empty() { page_of(&ta, g.a0) } else { None },
            page_b: if g.b1 > g.b0 || !tb.is_empty() { page_of(&tb, g.b0) } else { None },
            passage_a: para_of(&ta, g.a0, g.a1 > g.a0).map(|p| passage(&ta, p, g.a0)).unwrap_or_default(),
            passage_b: para_of(&tb, g.b0, g.b1 > g.b0).map(|p| passage(&tb, p, g.b0)).unwrap_or_default(),
        });
    }

    Ok(DiffResult { changes, stripped_a, stripped_b })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(texts: &[&str]) -> Vec<DiffPage> {
        texts.iter().enumerate().map(|(i, t)| DiffPage { page: i as u32 + 1, text: t.to_string() }).collect()
    }

    fn one(text: &str) -> Vec<DiffPage> {
        pages(&[text])
    }

    #[test]
    fn identical_text_has_no_changes() {
        let t = "1.1 The Tenant shall pay rent monthly.\n1.2 The Landlord may enter on notice.";
        assert!(diff_documents(&one(t), &one(t)).unwrap().changes.is_empty());
    }

    #[test]
    fn a_changed_number_is_one_replaced_change_with_both_sides() {
        let a = one("1.1 The Tenant shall pay 1450 dollars each month on the fifth day.");
        let b = one("1.1 The Tenant shall pay 1540 dollars each month on the fifth day.");
        let d = diff_documents(&a, &b).unwrap();
        assert_eq!(d.changes.len(), 1);
        let c = &d.changes[0];
        assert_eq!(c.kind, ChangeKind::Replaced);
        assert!(c.text_a.contains("1450") && c.text_b.contains("1540"));
        assert!(c.segments.iter().any(|s| s.op == Op::Delete && s.text == "1450"));
        assert!(c.segments.iter().any(|s| s.op == Op::Insert && s.text == "1540"));
        assert_eq!((c.page_a, c.page_b), (Some(1), Some(1)));
        assert!(c.passage_b.starts_with("1.1 The Tenant"));
    }

    #[test]
    fn a_dropped_not_and_an_added_not_are_found() {
        let a = one("2.1 The Tenant shall not sublease the premises.");
        let b = one("2.1 The Tenant shall sublease the premises.");
        let d = diff_documents(&a, &b).unwrap();
        assert_eq!(d.changes.len(), 1);
        assert_eq!(d.changes[0].kind, ChangeKind::Removed);
        assert!(d.changes[0].text_a.contains("not"));
        let d = diff_documents(&b, &a).unwrap();
        assert_eq!(d.changes[0].kind, ChangeKind::Added);
    }

    #[test]
    fn reflowed_lines_and_hyphenated_line_ends_are_not_changes() {
        let a = one("3.1 The Tenant shall main-\ntain the premises in good\ncondition at all times and\nreport any damage.");
        let b = one("3.1 The Tenant shall maintain the\npremises in good condition\nat all times and report any\ndamage.");
        assert!(diff_documents(&a, &b).unwrap().changes.is_empty());
    }

    #[test]
    fn curly_quotes_and_case_are_not_changes() {
        let a = one("4.1 The \u{201C}Premises\u{201D} are the tenant\u{2019}s unit.");
        let b = one("4.1 The \"premises\" are the Tenant's unit.");
        assert!(diff_documents(&a, &b).unwrap().changes.is_empty());
    }

    #[test]
    fn running_headers_footers_and_page_numbers_are_dropped() {
        let a = pages(&[
            "Lease Agreement - Confidential\n1.1 First clause text here.\nPage 1 of 3",
            "Lease Agreement - Confidential\n1.2 Second clause text here.\nPage 2 of 3",
            "Lease Agreement - Confidential\n1.3 Third clause text here.\nPage 3 of 3",
        ]);
        let b = pages(&[
            "Lease Agreement - Confidential (draft 2)\n1.1 First clause text here.\n- 1 -",
            "Lease Agreement - Confidential (draft 2)\n1.2 Second clause text here.\n- 2 -",
            "Lease Agreement - Confidential (draft 2)\n1.3 Third clause text here.\n- 3 -",
        ]);
        let d = diff_documents(&a, &b).unwrap();
        assert!(d.changes.is_empty(), "{:?}", d.changes);
        assert!(d.stripped_a.iter().any(|l| l.starts_with("Lease Agreement")));
        assert!(d.stripped_b.iter().any(|l| l.contains("draft 2")));
    }

    #[test]
    fn a_line_repeated_on_fewer_than_sixty_percent_of_pages_stays() {
        let a = pages(&["Note A\n1.1 One.", "1.2 Two.", "1.3 Three.", "1.4 Four.", "1.5 Five."]);
        let b = pages(&["1.1 One.", "1.2 Two.", "1.3 Three.", "1.4 Four.", "1.5 Five."]);
        let d = diff_documents(&a, &b).unwrap();
        assert_eq!(d.changes.len(), 1);
        assert_eq!(d.changes[0].kind, ChangeKind::Removed);
    }

    #[test]
    fn a_sentence_running_over_a_page_break_is_compared_as_one() {
        let a = pages(&["5.1 The Tenant shall return the keys and all access", "cards on the last day."]);
        let b = pages(&["5.1 The Tenant shall return the keys and all access cards on", "the last day."]);
        assert!(diff_documents(&a, &b).unwrap().changes.is_empty());
    }

    #[test]
    fn nearby_edits_group_and_far_edits_stay_apart() {
        let a = one("1.1 alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma");
        let b = one("1.1 alpha BETA gamma delta EPSILONX zeta eta theta iota kappa lambda mu nu xi omicron pi rho SIGMAX");
        let d = diff_documents(&a, &b).unwrap();
        assert_eq!(d.changes.len(), 2, "{:?}", d.changes);
    }

    #[test]
    fn totally_different_documents_say_so_instead_of_hanging() {
        let a = one(&(0..4000).map(|i| format!("a{i}")).collect::<Vec<_>>().join(" "));
        let b = one(&(0..4000).map(|i| format!("b{i}")).collect::<Vec<_>>().join(" "));
        assert!(diff_documents(&a, &b).unwrap_err().contains("too different"));
    }

    #[test]
    fn empty_documents() {
        assert!(diff_documents(&[], &[]).unwrap().changes.is_empty());
        let d = diff_documents(&[], &one("1.1 New text.")).unwrap();
        assert_eq!(d.changes.len(), 1);
        assert_eq!(d.changes[0].kind, ChangeKind::Added);
    }

    #[test]
    fn myers_matches_a_slow_reference_on_random_input() {
        // Edit distance with only insert and delete = n + m - 2 * LCS.
        let mut seed = 12345u64;
        let mut rnd = |m: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % m
        };
        for _ in 0..200 {
            let a: Vec<u32> = (0..rnd(14)).map(|_| rnd(4) as u32).collect();
            let b: Vec<u32> = (0..rnd(14)).map(|_| rnd(4) as u32).collect();
            let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for i in 0..a.len() {
                for j in 0..b.len() {
                    lcs[i + 1][j + 1] = if a[i] == b[j] { lcs[i][j] + 1 } else { lcs[i][j + 1].max(lcs[i + 1][j]) };
                }
            }
            let want = a.len() + b.len() - 2 * lcs[a.len()][b.len()];
            let script = myers(&a, &b, 100).unwrap();
            let got = script.iter().filter(|e| **e != Edit::Keep).count();
            assert_eq!(got, want, "{a:?} {b:?}");
            // Replaying the script reproduces both sequences.
            let (mut x, mut y) = (0, 0);
            for e in &script {
                match e {
                    Edit::Keep => {
                        assert_eq!(a[x], b[y]);
                        x += 1;
                        y += 1;
                    }
                    Edit::Del => x += 1,
                    Edit::Ins => y += 1,
                }
            }
            assert_eq!((x, y), (a.len(), b.len()));
        }
    }
}

#[cfg(test)]
mod fifty_edit_tests {
    use super::*;
    use crate::testsupport::edits::*;

    fn to_pages(p: Vec<Vec<String>>) -> Vec<DiffPage> {
        p.into_iter().enumerate().map(|(i, l)| DiffPage { page: i as u32 + 1, text: l.join("\n") }).collect()
    }

    #[test]
    fn fifty_planted_edits_all_appear_in_order_and_nothing_else_does() {
        let case = fifty();
        let a = to_pages(paginate(&wrap_paragraphs(&case.paragraphs_a, 70), 40, "Example Lease (first draft)"));
        let b = to_pages(paginate(&wrap_paragraphs(&case.paragraphs_b, 52), 33, "Example Lease (second draft) - confidential"));
        assert_ne!(a.len(), b.len(), "the copy is reflowed onto a different number of pages");

        let d = diff_documents(&a, &b).unwrap();
        assert_eq!(d.changes.len(), 50, "{}", d.changes.iter().map(|c| format!("{} | {}", c.text_a, c.text_b)).collect::<Vec<_>>().join("\n"));

        let mut last = 0usize;
        for e in &case.edits {
            let at = d.changes.iter().position(|c| {
                let para = if e.kind == "delete" { &c.passage_a } else { &c.passage_b };
                para.starts_with(&e.heading)
                    && e.old_words.as_ref().is_none_or(|w| c.text_a.contains(w.as_str()))
                    && e.new_words.as_ref().is_none_or(|w| c.text_b.contains(w.as_str()))
            });
            let at = at.unwrap_or_else(|| panic!("edit {} ({}) not found", e.index, e.kind));
            assert!(at >= last, "edit {} came out of order", e.index);
            last = at;
        }
        // Headers, footers and page numbers never show up.
        for c in &d.changes {
            for text in [&c.text_a, &c.text_b] {
                assert!(!text.contains("draft") && !text.contains("Page "), "{text}");
            }
        }
    }
}
