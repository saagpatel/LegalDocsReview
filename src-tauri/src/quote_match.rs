//! Quote matcher: is this quote really in the contract, and where?
//!
//! No dependencies and nothing from Tauri or the rest of the app, so other tools can reuse
//! the file as it is. The contract is given as pages; the answer says which page and which
//! byte range of the original page text to highlight.
//!
//! Steps:
//! 1. Fold both sides: ligatures, curly quotes, dashes, odd spaces, case, accents,
//!    hyphens inside a word and at the end of a line, runs of white space. Every folded
//!    character remembers the original page and byte range it came from.
//! 2. Look for the folded quote inside the folded contract (exact).
//! 3. If that fails, look for a close match (fuzzy), at 0.95 or better. A fuzzy match is
//!    refused when any number, month, may / shall / must / not, or other word that changes
//!    the meaning differs between the quote and the contract.
//!
//! A quote written with "..." between pieces must have every piece in order.

/// One page of a contract. `page` 0 means the page number is not known.
#[derive(Debug, Clone, Copy)]
pub struct PageText<'a> {
    pub page: u32,
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    Fuzzy,
}

/// A byte range of the original text of one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub page: u32,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuoteMatch {
    pub kind: MatchKind,
    /// 1.0 for an exact match, otherwise 1 minus edits over quote length.
    pub score: f64,
    /// One span per page the quote touches, in page order.
    pub spans: Vec<Span>,
}

/// Minimum similarity for a fuzzy match.
pub const FUZZY_THRESHOLD: f64 = 0.95;

#[derive(Clone, Copy)]
struct Origin {
    page_idx: usize,
    start: usize,
    end: usize,
}

struct Folded {
    chars: Vec<char>,
    origin: Vec<Origin>,
}

fn fold_char(c: char, out: &mut Vec<char>) {
    match c {
        'ﬁ' => out.extend(['f', 'i']),
        'ﬂ' => out.extend(['f', 'l']),
        'ﬀ' => out.extend(['f', 'f']),
        'ﬃ' => out.extend(['f', 'f', 'i']),
        'ﬄ' => out.extend(['f', 'f', 'l']),
        'ﬅ' | 'ﬆ' => out.extend(['s', 't']),
        'æ' => out.extend(['a', 'e']),
        'œ' => out.extend(['o', 'e']),
        'ß' => out.extend(['s', 's']),
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{00B4}' | '`' => out.push('\''),
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{00AB}' | '\u{00BB}' => out.push('"'),
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => out.push('-'),
        '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' => {}
        '\u{0300}'..='\u{036F}' => {}
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
        c if c.is_whitespace() => out.push(' '),
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => out.push('a'),
        'ç' | 'Ç' => out.push('c'),
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => out.push('e'),
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => out.push('i'),
        'ñ' | 'Ñ' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => out.push('o'),
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => out.push('u'),
        'ý' | 'ÿ' | 'Ý' => out.push('y'),
        c => out.extend(c.to_lowercase()),
    }
}

fn fold_pages(pages: &[&str], skip: &[Vec<(usize, usize)>]) -> Folded {
    // Stage 1: character folding, with a newline between pages.
    let mut chars: Vec<char> = Vec::new();
    let mut origin: Vec<Origin> = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    for (pi, text) in pages.iter().enumerate() {
        if pi > 0 {
            chars.push('\n');
            let end = pages[pi - 1].len();
            origin.push(Origin { page_idx: pi - 1, start: end, end });
        }
        let page_skip: &[(usize, usize)] = skip.get(pi).map(|v| v.as_slice()).unwrap_or(&[]);
        for (byte, c) in text.char_indices() {
            buf.clear();
            if page_skip.iter().any(|&(a, b)| byte >= a && byte < b) {
                // A running header, footer or page number: not part of the contract's sentences.
                fold_char('\n', &mut buf);
            } else {
                fold_char(c, &mut buf);
            }
            for &f in &buf {
                chars.push(f);
                origin.push(Origin { page_idx: pi, start: byte, end: byte + c.len_utf8() });
            }
        }
    }

    // Stage 2: drop hyphens inside a word or at a line end, then collapse white space.
    let n = chars.len();
    let mut out_chars: Vec<char> = Vec::with_capacity(n);
    let mut out_origin: Vec<Origin> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '-' {
            let prev_alpha = out_chars.last().is_some_and(|p| p.is_alphabetic());
            if prev_alpha {
                // Skip white space after the hyphen; a hyphen is dropped when it sits in a word
                // (no space) or when the white space holds a line break.
                let mut j = i + 1;
                let mut saw_newline = false;
                while j < n && (chars[j] == ' ' || chars[j] == '\n') {
                    if chars[j] == '\n' {
                        saw_newline = true;
                    }
                    j += 1;
                }
                let next_alpha = j < n && chars[j].is_alphabetic();
                if next_alpha && (j == i + 1 || saw_newline) {
                    i = j;
                    continue;
                }
            }
        }
        if c == ' ' || c == '\n' {
            let start_origin = origin[i];
            let mut j = i;
            while j < n && (chars[j] == ' ' || chars[j] == '\n') {
                j += 1;
            }
            if !out_chars.is_empty() && j < n {
                let end_origin = origin[j - 1];
                out_chars.push(' ');
                out_origin.push(Origin {
                    page_idx: start_origin.page_idx,
                    start: start_origin.start,
                    end: if end_origin.page_idx == start_origin.page_idx { end_origin.end } else { start_origin.end },
                });
            }
            i = j;
            continue;
        }
        out_chars.push(c);
        out_origin.push(origin[i]);
        i += 1;
    }
    Folded { chars: out_chars, origin: out_origin }
}

// ---- running headers, footers and page numbers -------------------------------------------------

fn is_page_number_line(line: &str) -> bool {
    let l = line.trim().to_lowercase();
    let l = l.trim_matches(|c: char| c == '-' || c == '\u{2013}' || c == '\u{2014}' || c == '|' || c.is_whitespace());
    let l = l.strip_prefix("page").map(str::trim).unwrap_or(l);
    let ok_num = |s: &str| !s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = l.split(|c: char| c.is_whitespace() || c == '/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [n] => ok_num(n),
        [n, m] => ok_num(n) && ok_num(m),
        [n, "of", m] => ok_num(n) && ok_num(m),
        _ => false,
    }
}

/// A line that opens a numbered paragraph ("5.2 Rent", "(a) The"): body text, never a running header.
fn opens_numbered_paragraph(line: &str) -> bool {
    let mut it = line.split_whitespace();
    let (Some(first), Some(_)) = (it.next(), it.next()) else { return false };
    let marked = first.contains('.') || first.ends_with(')');
    let core = first.trim_end_matches(['.', ')']);
    let numbered = marked && !core.is_empty() && core.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) && first.len() <= 8;
    numbered || (first.starts_with('(') && first.ends_with(')') && first.len() <= 5)
}

fn noise_key(line: &str) -> String {
    let folded = normalize(line);
    if folded.split_whitespace().count() > 10 {
        return folded;
    }
    folded.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()
}

/// Byte ranges, per page, of lines that are running headers and footers (the same short line at the
/// top or bottom of at least 60 percent of the pages) and bare page numbers. A quote that runs over a
/// page break is read across them.
pub fn noise_ranges(pages: &[&str]) -> Vec<Vec<(usize, usize)>> {
    let per_page: Vec<Vec<(usize, usize, &str)>> = pages
        .iter()
        .map(|text| {
            let mut out = Vec::new();
            let mut at = 0;
            for line in text.split('\n') {
                if !line.trim().is_empty() {
                    out.push((at, at + line.len(), line.trim()));
                }
                at += line.len() + 1;
            }
            out
        })
        .collect();
    let n = pages.len();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if n >= 3 {
        for lines in &per_page {
            let mut seen: Vec<String> = Vec::new();
            for (i, (_, _, l)) in lines.iter().enumerate() {
                if i < 3 || i + 3 >= lines.len() {
                    let k = noise_key(l);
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
    per_page
        .iter()
        .map(|lines| {
            let len = lines.len();
            lines
                .iter()
                .enumerate()
                .filter(|(i, (_, _, l))| {
                    let edge = *i < 3 || i + 3 >= len;
                    edge && (is_page_number_line(l)
                        || (n >= 3 && !opens_numbered_paragraph(l) && counts.get(&noise_key(l)).copied().unwrap_or(0) >= need))
                })
                .map(|(_, (a, b, _))| (*a, *b))
                .collect()
        })
        .collect()
}

/// Fold a piece of text the same way the matcher folds contracts and quotes.
pub fn normalize(text: &str) -> String {
    fold_pages(&[text], &[]).chars.into_iter().collect()
}

fn find_exact(doc: &[char], pat: &[char], from: usize) -> Option<usize> {
    let m = pat.len();
    if m == 0 || doc.len() < m {
        return None;
    }
    let first = pat[0];
    let last_start = doc.len() - m;
    let mut i = from;
    while i <= last_start {
        if doc[i] == first && doc[i..i + m] == *pat {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_all(doc: &[char], pat: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = find_exact(doc, pat, from) {
        out.push(p);
        from = p + 1;
    }
    out
}

// ---- guard words -------------------------------------------------------------------

const GUARD_WORDS: &[&str] = &[
    // the words the promise is about
    "may", "shall", "must", "not", "no", "nor", "never", "cannot", "without", "will", "should",
    "only", "any", "all", "each", "either", "neither", "both", "unless", "except", "provided",
    // who does it
    "landlord", "tenant", "lessor", "lessee", "licensor", "licensee", "buyer", "seller",
    "client", "provider", "employer", "employee", "disclosing", "receiving", "company",
    "contractor", "customer", "vendor",
    // amounts, counts, times, directions
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
    "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    "hundred", "thousand", "million", "billion", "first", "second", "third", "fourth", "fifth",
    "half", "double", "triple", "percent", "daily", "weekly", "monthly", "quarterly", "annually",
    "before", "after", "within", "less", "more", "least", "most", "increase", "decrease",
    "january", "february", "march", "april", "june", "july", "august", "september",
    "october", "november", "december",
];

fn is_guard_word(w: &str) -> bool {
    GUARD_WORDS.contains(&w)
}

/// Words and numbers of a folded string. A number keeps inner `,` `.` `/` `:` `-`
/// (so 1,000.50 and 05/06 are single tokens).
fn tokens(s: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c.is_alphanumeric() {
            let mut j = i;
            let numeric = c.is_ascii_digit();
            while j < s.len() {
                let d = s[j];
                if d.is_alphanumeric() {
                    j += 1;
                } else if numeric
                    && matches!(d, ',' | '.' | '/' | ':' | '-')
                    && j + 1 < s.len()
                    && s[j + 1].is_ascii_digit()
                {
                    j += 1;
                } else {
                    break;
                }
            }
            out.push(s[i..j].iter().collect());
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn guard_tokens(s: &[char]) -> Vec<String> {
    tokens(s)
        .into_iter()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()) || is_guard_word(t))
        .collect()
}

fn word_boundary_left(doc: &[char], mut i: usize) -> usize {
    while i > 0 && doc[i - 1].is_alphanumeric() && doc[i].is_alphanumeric() {
        i -= 1;
    }
    i
}

fn word_boundary_right(doc: &[char], mut j: usize) -> usize {
    while j < doc.len() && j > 0 && doc[j - 1].is_alphanumeric() && doc[j].is_alphanumeric() {
        j += 1;
    }
    j
}

/// True when a fuzzy match did not change a number or a meaning-bearing word.
fn guard_passes(doc: &[char], start: usize, end: usize, quote: &[char]) -> bool {
    let s = word_boundary_left(doc, start);
    let e = word_boundary_right(doc, end);
    guard_tokens(&doc[s..e]) == guard_tokens(quote)
}

// ---- fuzzy search ---------------------------------------------------------------------

struct Candidate {
    cost: usize,
    start: usize,
    end: usize,
}

/// Best approximate occurrence of `pat` inside `region`, by edit distance, with free start and end.
fn best_in_region(region: &[char], pat: &[char], max_cost: usize) -> Option<Candidate> {
    let m = pat.len();
    let n = region.len();
    let mut prev: Vec<(u32, u32)> = (0..=n).map(|j| (0, j as u32)).collect();
    let mut cur: Vec<(u32, u32)> = vec![(0, 0); n + 1];
    for i in 1..=m {
        cur[0] = (i as u32, 0);
        for j in 1..=n {
            let sub = prev[j - 1];
            let sub = (sub.0 + u32::from(pat[i - 1] != region[j - 1]), sub.1);
            let del = (prev[j].0 + 1, prev[j].1);
            let ins = (cur[j - 1].0 + 1, cur[j - 1].1);
            let mut best = sub;
            if del.0 < best.0 {
                best = del;
            }
            if ins.0 < best.0 {
                best = ins;
            }
            cur[j] = best;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let mut best: Option<Candidate> = None;
    for j in 0..=n {
        let (cost, start) = prev[j];
        if cost as usize <= max_cost && best.as_ref().is_none_or(|b| (cost as usize) < b.cost) {
            best = Some(Candidate { cost: cost as usize, start: start as usize, end: j });
        }
    }
    best
}

fn find_fuzzy(doc: &[char], quote: &[char]) -> Option<(usize, usize, f64)> {
    let m = quote.len();
    let k = ((1.0 - FUZZY_THRESHOLD) * m as f64 + 1e-9).floor() as usize;
    if k == 0 || doc.len() < m / 2 {
        return None;
    }
    let parts = k + 1;
    let chunk = m / parts;
    if chunk < 4 {
        return None;
    }
    // Pigeonhole: with at most k edits, one of k+1 chunks is untouched.
    let mut windows: Vec<(usize, usize)> = Vec::new();
    for p in 0..parts {
        let off = p * chunk;
        let pat = &quote[off..off + chunk];
        for hit in find_all(doc, pat) {
            let lo = hit.saturating_sub(off + k);
            let hi = (hit + (m - off) + k).min(doc.len());
            windows.push((lo, hi));
        }
    }
    windows.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (lo, hi) in windows {
        match merged.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    let mut cands: Vec<Candidate> = Vec::new();
    for (lo, hi) in merged {
        if let Some(mut c) = best_in_region(&doc[lo..hi], quote, k) {
            c.start += lo;
            c.end += lo;
            cands.push(c);
        }
    }
    cands.sort_by_key(|c| c.cost);
    for c in cands {
        if c.end > c.start && guard_passes(doc, c.start, c.end, quote) {
            return Some((c.start, c.end, 1.0 - c.cost as f64 / m as f64));
        }
    }
    None
}

// ---- public search --------------------------------------------------------------------

fn spans_for(folded: &Folded, pages: &[PageText], start: usize, end: usize) -> Vec<Span> {
    let mut per_page: Vec<Option<(usize, usize)>> = vec![None; pages.len()];
    for o in &folded.origin[start..end] {
        if o.start == o.end {
            continue;
        }
        let slot = &mut per_page[o.page_idx];
        *slot = Some(match *slot {
            None => (o.start, o.end),
            Some((s, e)) => (s.min(o.start), e.max(o.end)),
        });
    }
    per_page
        .into_iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let (mut s, mut e) = r?;
            let text = pages[i].text;
            // A space between two words can map to a line break at the edge: keep the highlight to the words.
            while s < e && text[s..].chars().next().is_some_and(|c| c.is_whitespace()) {
                s += text[s..].chars().next().map_or(1, |c| c.len_utf8());
            }
            while e > s && text[..e].chars().next_back().is_some_and(|c| c.is_whitespace()) {
                e -= text[..e].chars().next_back().map_or(1, |c| c.len_utf8());
            }
            (e > s).then_some(Span { page: pages[i].page, start: s, end: e })
        })
        .collect()
}

fn split_fragments(quote: &str) -> Vec<String> {
    let q = quote.replace('…', "...");
    q.split("...").map(|s| s.to_string()).collect()
}

fn search_one(folded: &Folded, doc_from: usize, frag: &[char]) -> Option<(usize, usize, MatchKind, f64)> {
    let doc = &folded.chars[doc_from..];
    if let Some(p) = find_exact(doc, frag, 0) {
        return Some((doc_from + p, doc_from + p + frag.len(), MatchKind::Exact, 1.0));
    }
    find_fuzzy(doc, frag).map(|(s, e, score)| (doc_from + s, doc_from + e, MatchKind::Fuzzy, score))
}

/// Find `quote` in the pages. `None` means the quote is not confirmed.
pub fn find_quote(pages: &[PageText], quote: &str) -> Option<QuoteMatch> {
    let texts: Vec<&str> = pages.iter().map(|p| p.text).collect();
    let folded = fold_pages(&texts, &noise_ranges(&texts));

    let mut fragments: Vec<Vec<char>> = split_fragments(quote)
        .iter()
        .map(|f| normalize(f).trim().chars().collect::<Vec<char>>())
        .filter(|f| !f.is_empty())
        .collect();
    if fragments.is_empty() {
        return None;
    }
    // Very short pieces between ellipses carry no weight; a quote that is only such pieces is refused.
    if fragments.len() > 1 {
        fragments.retain(|f| f.len() >= 8);
        if fragments.is_empty() {
            return None;
        }
    }

    let mut cursor = 0;
    let mut first_start = None;
    let mut last_end = 0;
    let mut kind = MatchKind::Exact;
    let mut score: f64 = 1.0;
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for frag in &fragments {
        let (s, e, k, sc) = search_one(&folded, cursor, frag)?;
        if k == MatchKind::Fuzzy {
            kind = MatchKind::Fuzzy;
        }
        score = score.min(sc);
        first_start.get_or_insert(s);
        ranges.push((s, e));
        last_end = e;
        cursor = e;
    }
    let _ = (first_start, last_end);
    let mut spans: Vec<Span> = Vec::new();
    for (s, e) in ranges {
        for sp in spans_for(&folded, pages, s, e) {
            match spans.iter_mut().find(|x| x.page == sp.page) {
                Some(x) => {
                    x.start = x.start.min(sp.start);
                    x.end = x.end.max(sp.end);
                }
                None => spans.push(sp),
            }
        }
    }
    Some(QuoteMatch { kind, score, spans })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Vec<PageText<'_>> {
        vec![PageText { page: 1, text }]
    }

    const LEASE: &str = "5.2 Rent. The Tenant shall pay monthly rent of $1,450.00 on the 5th day of each month.\n\
        The Tenant shall not sublease the premises without written consent of the Landlord.\n\
        The Landlord may enter on 48 hours notice. The term ends on March 31, 2031.";

    #[test]
    fn exact_quote_is_found_with_offsets_back_to_the_original() {
        let pages = one(LEASE);
        let q = "The Tenant shall not sublease the premises";
        let m = find_quote(&pages, q).unwrap();
        assert_eq!(m.kind, MatchKind::Exact);
        let sp = &m.spans[0];
        assert_eq!(&LEASE[sp.start..sp.end], q);
    }

    #[test]
    fn case_curly_quotes_and_spacing_do_not_matter() {
        let text = "The “Premises” means  the\n  building at 12 Example Road, and the tenant's parking.";
        let pages = one(text);
        let m = find_quote(&pages, "the \"premises\" means the building at 12 example road, and the tenant’s parking").unwrap();
        assert_eq!(m.kind, MatchKind::Exact);
        let sp = &m.spans[0];
        assert!(text[sp.start..sp.end].starts_with("The “Premises”"));
        assert!(text[sp.start..sp.end].ends_with("parking"));
    }

    #[test]
    fn ligatures_in_the_contract_match_plain_letters() {
        let text = "The o\u{FB03}ce and the \u{FB01}rst \u{FB02}oor are included.";
        let m = find_quote(&one(text), "The office and the first floor are included").unwrap();
        assert_eq!(m.kind, MatchKind::Exact);
        assert_eq!(&text[m.spans[0].start..m.spans[0].end], "The o\u{FB03}ce and the \u{FB01}rst \u{FB02}oor are included");
    }

    #[test]
    fn hyphenated_line_ends_are_joined() {
        let text = "The Tenant shall main-\ntain the premises in good con-\ndition at all times.";
        let m = find_quote(&one(text), "The Tenant shall maintain the premises in good condition at all times.").unwrap();
        assert_eq!(m.kind, MatchKind::Exact);
        assert_eq!(m.spans[0].start, 0);
    }

    #[test]
    fn a_real_hyphen_in_a_word_matches_with_or_without_it() {
        let text = "The non-compete lasts for 12-18 months.";
        assert!(find_quote(&one(text), "The non-compete lasts for 12-18 months").is_some());
        assert!(find_quote(&one(text), "The noncompete lasts for 12-18 months").is_some());
        // The hyphen between digits is a range, not a line-break artefact.
        assert!(find_quote(&one(text), "The non-compete lasts for 1218 months").is_none());
    }

    #[test]
    fn a_quote_joined_across_two_pages() {
        let pages = vec![
            PageText { page: 4, text: "Section 9. The Tenant shall return the keys and all access" },
            PageText { page: 5, text: "cards to the Landlord on the last day of the term. Section 10." },
        ];
        let m = find_quote(&pages, "The Tenant shall return the keys and all access cards to the Landlord").unwrap();
        assert_eq!(m.spans.len(), 2);
        assert_eq!((m.spans[0].page, m.spans[1].page), (4, 5));
        assert!(pages[0].text[m.spans[0].start..m.spans[0].end].ends_with("access"));
        assert!(pages[1].text[m.spans[1].start..m.spans[1].end].starts_with("cards"));
    }

    #[test]
    fn a_word_split_by_a_hyphen_across_pages_is_joined() {
        let pages = vec![
            PageText { page: 1, text: "The Landlord shall return the deposit with inter-" },
            PageText { page: 2, text: "est within thirty days." },
        ];
        assert!(find_quote(&pages, "return the deposit with interest within thirty days").is_some());
    }

    #[test]
    fn a_fake_sentence_is_not_confirmed() {
        let m = find_quote(&one(LEASE), "The Tenant shall keep exactly seven goldfish in the lobby.");
        assert!(m.is_none());
    }

    // ---- fuzzy: small damage is accepted, meaning changes are not ----------------------

    const LONG: &str = "The Tenant shall pay monthly rent of $1,450.00 to the Landlord on or before the 5th day of each calendar month during the term of this Lease, without deduction or set-off, and shall pay a late charge of 5 percent on any amount more than 10 days overdue.";

    #[test]
    fn a_small_typo_is_accepted_as_fuzzy_and_still_highlights() {
        let q = "The Tenant shall pay monthly rent of $1,450.00 to the Landlord on or before the 5th day of each calender month during the term of this Lease, without deduction or set-off, and shall pay a late charge of 5 percent on any amount more than 10 days overdue.";
        let m = find_quote(&one(LONG), q).unwrap();
        assert_eq!(m.kind, MatchKind::Fuzzy);
        assert!(m.score >= FUZZY_THRESHOLD);
        assert_eq!(m.spans[0].start, 0);
    }

    #[test]
    fn a_dropped_word_far_from_any_guard_word_is_accepted() {
        let q = LONG.replace("calendar ", "");
        let m = find_quote(&one(LONG), &q).unwrap();
        assert_eq!(m.kind, MatchKind::Fuzzy);
    }

    #[test]
    fn a_changed_number_is_refused() {
        for (from, to) in [("$1,450.00", "$1,540.00"), ("5th day", "6th day"), ("10 days", "15 days"), ("5 percent", "8 percent")] {
            let q = LONG.replace(from, to);
            assert!(find_quote(&one(LONG), &q).is_none(), "accepted a changed {from} -> {to}");
        }
    }

    #[test]
    fn a_changed_date_is_refused() {
        let doc = "This Lease begins on January 15, 2027 and ends on December 31, 2031, unless ended sooner under the terms stated in Section 14 of this Lease.";
        for (from, to) in [("January 15, 2027", "January 16, 2027"), ("January", "February"), ("2031", "2032"), ("December 31", "December 30")] {
            let q = doc.replace(from, to);
            assert!(find_quote(&one(doc), &q).is_none(), "accepted {from} -> {to}");
        }
    }

    #[test]
    fn a_changed_may_shall_must_or_not_is_refused() {
        let doc = "The Tenant shall keep the premises clean and shall not keep animals on the premises, and the Landlord may enter to inspect the premises on notice.";
        for (from, to) in [("shall keep", "may keep"), ("shall not keep", "shall keep"), ("may enter", "must enter"), ("may enter", "shall enter")] {
            let q = doc.replace(from, to);
            assert!(find_quote(&one(doc), &q).is_none(), "accepted {from} -> {to}");
        }
    }

    #[test]
    fn a_dropped_not_is_refused_even_in_a_long_quote() {
        let doc = format!("{LONG} The Tenant shall not sublease the premises or assign this Lease without the prior written consent of the Landlord, which consent may be withheld.");
        let q = doc.replace("shall not sublease", "shall sublease");
        assert!(find_quote(&one(&doc), &q).is_none());
        let q2 = doc.replace("may be withheld", "may not be withheld");
        assert!(find_quote(&one(&doc), &q2).is_none());
    }

    #[test]
    fn swapping_the_party_is_refused() {
        let q = LONG.replace("The Tenant shall pay", "The Landlord shall pay");
        assert!(find_quote(&one(LONG), &q).is_none());
    }

    #[test]
    fn short_quotes_must_match_exactly() {
        // Under 20 characters, 5 percent is less than one edit.
        assert!(find_quote(&one(LEASE), "Tenant shall payy").is_none());
        // One typo in 33 characters is within 0.95.
        assert_eq!(find_quote(&one(LEASE), "The Tenant shall pay monthly rant").unwrap().kind, MatchKind::Fuzzy);
    }

    #[test]
    fn ellipsis_joins_pieces_in_order() {
        let ok = "The Tenant shall pay monthly rent of $1,450.00 ... on the 5th day of each month";
        assert!(find_quote(&one(LEASE), ok).is_some());
        let wrong_order = "The Landlord may enter on 48 hours notice ... The Tenant shall pay monthly rent";
        assert!(find_quote(&one(LEASE), wrong_order).is_none());
    }

    #[test]
    fn empty_and_tiny_quotes_are_not_confirmed() {
        assert!(find_quote(&one(LEASE), "").is_none());
        assert!(find_quote(&one(LEASE), "   ").is_none());
        assert!(find_quote(&one(LEASE), "...").is_none());
    }

    #[test]
    fn offsets_survive_multibyte_text() {
        let text = "Café “Rue” — rent is 100 per month; the tenant shall pay promptly.";
        let m = find_quote(&one(text), "the tenant shall pay promptly").unwrap();
        let sp = &m.spans[0];
        assert_eq!(&text[sp.start..sp.end], "the tenant shall pay promptly");
    }

    #[test]
    fn a_quote_is_read_across_a_running_footer_and_header() {
        let mk = |n: usize, body: &str| format!("Example Lease Agreement\n{body}\nPage {n} of 5");
        let p1 = mk(1, "Section 1. First clause text here for the tenant.\nSection 2. The Tenant shall return the keys and all access");
        let p2 = mk(2, "cards to the Landlord on the last day of the term.\nSection 3. Other text for the parties to read.");
        let p3 = mk(3, "Section 4. Third page body text for the tenant to read.");
        let p4 = mk(4, "Section 5. Fourth page body text for the tenant to read.");
        let p5 = mk(5, "Section 6. Fifth page body text for the tenant to read.");
        let pages = vec![
            PageText { page: 1, text: &p1 },
            PageText { page: 2, text: &p2 },
            PageText { page: 3, text: &p3 },
            PageText { page: 4, text: &p4 },
            PageText { page: 5, text: &p5 },
        ];
        let q = "The Tenant shall return the keys and all access cards to the Landlord on the last day of the term.";
        let m = find_quote(&pages, q).unwrap();
        assert_eq!(m.kind, MatchKind::Exact);
        assert_eq!(m.spans.len(), 2);
        // The highlight does not swallow the footer or the header.
        let a = &p1[m.spans[0].start..m.spans[0].end];
        assert!(a.ends_with("access"), "{a}");
        let b = &p2[m.spans[1].start..m.spans[1].end];
        assert!(b.starts_with("cards") && !b.contains("Example"), "{b}");
    }

    #[test]
    fn body_lines_that_happen_to_repeat_are_not_treated_as_headers() {
        let body = "1.1 The Tenant shall pay rent on the first day.";
        let tails = ["alpha beta", "gamma delta", "epsilon zeta", "eta theta", "iota kappa"];
        let texts: Vec<String> = tails.iter().map(|t| format!("{body}\nmore text about {t} follows")).collect();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        assert!(noise_ranges(&refs).iter().all(|r| r.is_empty()));
    }

    #[test]
    fn page_number_lines_are_noise_even_in_a_two_page_document() {
        let r = noise_ranges(&["Section 1. Text.\n- 1 -", "Section 2. Text.\n- 2 -"]);
        assert_eq!(r[0].len(), 1);
        assert_eq!(r[1].len(), 1);
    }

    #[test]
    fn normalize_is_stable() {
        assert_eq!(normalize("  The  “Rent”\n is\u{00A0}due. "), "the \"rent\" is due.");
    }
}
