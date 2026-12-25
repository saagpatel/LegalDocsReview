//! Is this quote really in the contract, and where?
//!
//! No dependencies and nothing from the rest of the app. The contract is given as pages; the
//! answer is the byte ranges of the original page text that hold the quote.
//!
//! Both sides are folded first: case, curly quotes, ligatures, accents, odd spaces, line breaks
//! and hyphens inside a word do not count. Every folded character remembers where it came from.
//! Then the folded quote must stand in the folded contract word for word. A quote may not start or
//! end inside a word or a number, so "rent of 1,000" is not found in "rent of 1,000,000".
//! Running headers, footers and page numbers are skipped where a quote runs over a page edge.

/// A quote of fewer words than this proves nothing and is not looked for.
const MIN_WORDS: usize = 3;

/// One page of a contract. `page` 0 means the page number is not known.
#[derive(Clone, Copy)]
pub struct PageText<'a> {
    pub page: u32,
    pub text: &'a str,
}

/// A byte range of the original text of one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub page: u32,
    pub start: usize,
    pub end: usize,
}

/// Where a folded character came from: page index and byte range.
#[derive(Clone, Copy)]
struct Origin {
    page: usize,
    start: usize,
    end: usize,
}

struct Folded {
    chars: Vec<char>,
    origin: Vec<Origin>,
}

/// A contract made ready for looking up quotes.
pub struct Contract<'a> {
    pages: Vec<PageText<'a>>,
    whole: Folded,
    without_edges: Folded,
}

impl<'a> Contract<'a> {
    pub fn new(pages: Vec<PageText<'a>>) -> Self {
        let texts: Vec<&str> = pages.iter().map(|p| p.text).collect();
        let whole = fold_pages(&texts, &[]);
        let without_edges = fold_pages(&texts, &edge_lines(&texts));
        Self { pages, whole, without_edges }
    }

    /// Where the quote stands, one span per page it touches. `None`: it is not confirmed.
    pub fn find(&self, quote: &str) -> Option<Vec<Span>> {
        let quote = fold_quote(quote);
        let words = quote.split(|c| *c == ' ').filter(|w| w.iter().any(|c| c.is_alphanumeric())).count();
        if words < MIN_WORDS {
            return None;
        }
        [&self.whole, &self.without_edges]
            .into_iter()
            .find_map(|text| find_words(&text.chars, &quote).map(|at| self.spans(text, at, at + quote.len())))
    }

    fn spans(&self, text: &Folded, start: usize, end: usize) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        let mut last_page = None;
        for (c, o) in text.chars[start..end].iter().zip(&text.origin[start..end]) {
            if *c == ' ' {
                continue;
            }
            match spans.last_mut() {
                Some(s) if last_page == Some(o.page) => s.end = o.end,
                _ => spans.push(Span { page: self.pages[o.page].page, start: o.start, end: o.end }),
            }
            last_page = Some(o.page);
        }
        spans
    }
}

fn fold_char(c: char, out: &mut Vec<char>) {
    match c {
        'ﬁ' => out.extend(['f', 'i']),
        'ﬂ' => out.extend(['f', 'l']),
        'ﬀ' => out.extend(['f', 'f']),
        'ﬃ' => out.extend(['f', 'f', 'i']),
        'ﬄ' => out.extend(['f', 'f', 'l']),
        'ﬅ' | 'ﬆ' => out.extend(['s', 't']),
        'æ' | 'Æ' => out.extend(['a', 'e']),
        'œ' | 'Œ' => out.extend(['o', 'e']),
        'ß' => out.extend(['s', 's']),
        '\u{2018}'..='\u{201B}' | '\u{2032}' | '\u{00B4}' | '`' => out.push('\''),
        '\u{201C}'..='\u{201F}' | '\u{2033}' | '«' | '»' => out.push('"'),
        '\u{2010}'..='\u{2013}' | '\u{2212}' => out.push('-'),
        // A long dash parts two phrases, so it never glues two words together.
        '\u{2014}' | '\u{2015}' => out.extend([' ', '-', ' ']),
        '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{0300}'..='\u{036F}' => {}
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
        c if c.is_whitespace() => out.push(' '),
        c => out.extend(c.to_lowercase().map(plain_letter)),
    }
}

fn plain_letter(c: char) -> char {
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Fold the pages into one text. `skip` holds byte ranges per page that count as white space.
fn fold_pages(pages: &[&str], skip: &[Vec<(usize, usize)>]) -> Folded {
    let mut raw: Vec<(char, Origin)> = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    for (page, text) in pages.iter().enumerate() {
        let skipped = skip.get(page).map_or(&[][..], |v| v.as_slice());
        for (start, c) in text.char_indices() {
            buf.clear();
            let gone = skipped.iter().any(|&(a, b)| start >= a && start < b);
            fold_char(if gone { '\n' } else { c }, &mut buf);
            let origin = Origin { page, start, end: start + c.len_utf8() };
            raw.extend(buf.iter().map(|f| (*f, origin)));
        }
        raw.push(('\n', Origin { page, start: text.len(), end: text.len() }));
    }

    // Drop hyphens inside a word or at a line end, and make every run of white space one space.
    let blank = |i: usize| raw.get(i).is_some_and(|r| r.0 == ' ' || r.0 == '\n');
    let mut out = Folded { chars: Vec::with_capacity(raw.len()), origin: Vec::with_capacity(raw.len()) };
    let mut i = 0;
    while i < raw.len() {
        let (c, origin) = raw[i];
        let mut j = i + 1;
        if c == '-' && out.chars.last().is_some_and(|p| p.is_alphabetic()) {
            while blank(j) {
                j += 1;
            }
            let line_end = raw[i + 1..j].iter().any(|r| r.0 == '\n');
            if (j == i + 1 || line_end) && raw.get(j).is_some_and(|r| r.0.is_alphabetic()) {
                i = j;
                continue;
            }
            j = i + 1;
        }
        if blank(i) {
            while blank(j) {
                j += 1;
            }
            if out.chars.is_empty() || j >= raw.len() {
                i = j;
                continue;
            }
        }
        out.chars.push(if blank(i) { ' ' } else { c });
        out.origin.push(origin);
        i = j;
    }
    out
}

fn fold(text: &str) -> Vec<char> {
    fold_pages(&[text], &[]).chars
}

/// The folded quote without the marks a model puts around it: quotation marks, a closing stop, and
/// the `[Page 3]` lines this app itself adds to the text the model reads.
fn fold_quote(quote: &str) -> Vec<char> {
    let mut text: String = fold(quote).into_iter().collect();
    while let Some(at) = text.find("[page ") {
        let Some(len) = text[at..].find(']') else { break };
        if !text[at + 6..at + len].chars().all(|c| c.is_ascii_digit()) {
            break;
        }
        text.replace_range(at..=at + len, " ");
    }
    let trimmed = text
        .trim_start_matches(['"', '\'', ' '])
        .trim_end_matches(['"', '\'', ' ', '.', ',', ';', ':']);
    fold(trimmed)
}

/// True when a cut before `at` would fall inside a word or a number.
fn cuts_a_word(text: &[char], at: usize) -> bool {
    if at == 0 || at >= text.len() {
        return false;
    }
    let (a, b) = (text[at - 1], text[at]);
    let before = at.checked_sub(2).map(|i| text[i]);
    let after = text.get(at + 1).copied();
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphabetic());
    let mark = |c: char| matches!(c, ',' | '.' | '/' | ':' | '-');
    (a.is_alphanumeric() && b.is_alphanumeric())
        || (digit(Some(a)) && mark(b) && digit(after))
        || (mark(a) && digit(Some(b)) && digit(before))
        || (digit(Some(a)) && b == '%')
        || (letter(Some(a)) && b == '\'' && letter(after))
        || (a == '\'' && letter(Some(b)) && letter(before))
}

fn find_words(text: &[char], quote: &[char]) -> Option<usize> {
    let last = text.len().checked_sub(quote.len())?;
    (0..=last).find(|&i| {
        text[i] == quote[0]
            && text[i..i + quote.len()] == *quote
            && !cuts_a_word(text, i)
            && !cuts_a_word(text, i + quote.len())
    })
}

// ---- running headers, footers and page numbers ----

/// The number of a line that is nothing but a page number, and whether it says "page" or "of".
fn page_number(line: &str) -> Option<(usize, bool)> {
    let line = line.to_lowercase();
    let line = line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '\u{2013}' | '\u{2014}' | '|'));
    let (line, named) = line.strip_prefix("page").map_or((line, false), |l| (l.trim(), true));
    let number = |s: &str| if s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit()) { s.parse().ok() } else { None };
    match line.split_whitespace().collect::<Vec<_>>().as_slice() {
        [n] => number(n).map(|n| (n, named)),
        [n, "of", m] => number(m).and(number(n)).map(|n| (n, true)),
        _ => None,
    }
}

/// A line that opens a numbered paragraph ("5.2 Rent", "(a) The") is never a running header.
fn opens_a_paragraph(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let (Some(first), Some(_)) = (words.next(), words.next()) else { return false };
    let core = first.trim_end_matches(['.', ')']);
    let numbered = first.contains(['.', ')']) && core.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    numbered || (first.starts_with('(') && first.ends_with(')') && first.len() <= 5)
}

/// What makes two lines on different pages the same running line: the same words, or the same words
/// around a number that grows by one with every page.
fn running_keys(line: &str, page: usize) -> Vec<String> {
    let folded: String = fold(line).into_iter().collect();
    let words: Vec<&str> = folded.split(' ').collect();
    let mut keys = vec![folded.clone()];
    for (i, w) in words.iter().enumerate() {
        if let Some((n, _)) = page_number(w) {
            let rest = [words[..i].join(" "), words[i + 1..].join(" ")].join("#");
            keys.push(format!("{rest}@{}", n as i64 - page as i64));
        }
    }
    keys
}

/// Byte ranges, per page, of the lines at the top and bottom that are not part of the contract's
/// sentences: lines that run through at least 60 percent of the pages (three pages or more), and
/// page numbers. A bare number counts only when the page before or after goes on counting.
fn edge_lines(pages: &[&str]) -> Vec<Vec<(usize, usize)>> {
    let lines: Vec<Vec<(usize, &str)>> = pages
        .iter()
        .map(|text| {
            let mut at = 0;
            text.split('\n')
                .filter_map(|l| {
                    let start = at;
                    at += l.len() + 1;
                    (!l.trim().is_empty()).then_some((start, l))
                })
                .collect()
        })
        .collect();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut numbers: Vec<Vec<usize>> = Vec::new();
    for (page, page_lines) in lines.iter().enumerate() {
        let len = page_lines.len();
        let edge: Vec<&str> = page_lines.iter().enumerate().filter(|(i, _)| *i < 3 || i + 3 >= len).map(|(_, (_, l))| *l).collect();
        let keys: std::collections::BTreeSet<String> = edge.iter().flat_map(|l| running_keys(l, page)).collect();
        for k in keys {
            *counts.entry(k).or_insert(0) += 1;
        }
        numbers.push(edge.iter().filter_map(|l| page_number(l)).map(|(n, _)| n).collect());
    }
    let need = (pages.len() * 3).div_ceil(5).max(3);
    let counted = |page: Option<usize>, n: usize| page.and_then(|p| numbers.get(p)).is_some_and(|v| v.contains(&n));
    let is_edge = |page: usize, line: &str| {
        if let Some((n, named)) = page_number(line) {
            return named || (n > 1 && counted(page.checked_sub(1), n - 1)) || counted(Some(page + 1), n + 1);
        }
        !opens_a_paragraph(line) && running_keys(line, page).iter().any(|k| counts[k] >= need)
    };
    lines
        .iter()
        .enumerate()
        .map(|(page, page_lines)| {
            let top = page_lines.iter().take(3).take_while(|(_, l)| is_edge(page, l));
            let bottom = page_lines.iter().rev().take(3).take_while(|(_, l)| is_edge(page, l));
            top.chain(bottom).map(|(start, l)| (*start, start + l.len())).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(pages: &[&'a str], quote: &str) -> Vec<(u32, &'a str)> {
        let list = pages.iter().enumerate().map(|(i, text)| PageText { page: i as u32 + 1, text }).collect();
        let spans = Contract::new(list).find(quote).unwrap_or_default();
        spans.into_iter().map(|s| (s.page, &pages[s.page as usize - 1][s.start..s.end])).collect()
    }

    const LEASE: &str = "5.2 Rent. The Tenant shall pay monthly rent of $1,450.00 on the 5th day of each month.\n\
        The Tenant shall not sublease the premises without written consent of the Landlord.\n\
        The Landlord may enter on 48 hours notice. The term ends on March 31, 2031.";

    #[test]
    fn a_quote_is_found_with_offsets_back_to_the_original() {
        let q = "The Tenant shall not sublease the premises";
        assert_eq!(found(&[LEASE], q), vec![(1, q)]);
    }

    #[test]
    fn typography_and_line_breaks_do_not_matter() {
        let text = "Café: the “Premises” means  the\n  o\u{FB03}ce on the \u{FB01}rst \u{FB02}oor, kept in good con-\ndition — and the tenant's non-exclusive parking.";
        let q = "the \"PREMISES\" means the office on the first floor, kept in good condition — and the tenant’s nonexclusive parking.";
        let hit = found(&[text], q);
        assert!(hit[0].1.starts_with("the “Premises”") && hit[0].1.ends_with("parking"), "{hit:?}");
    }

    #[test]
    fn marks_the_model_adds_around_a_quote_do_not_matter() {
        assert_eq!(found(&[LEASE], "“The Landlord may enter on 48 hours notice;”").len(), 1);
        assert_eq!(found(&["The keys and all", "cards go back."], "The keys and all [Page 2] cards go back").len(), 2);
    }

    /// What decides about a contract: a number, a date, a may, a shall, a must, a not, a party.
    #[test]
    fn a_changed_or_dropped_word_is_not_confirmed() {
        for (from, to) in [
            ("$1,450.00", "$1,540.00"),
            ("$1,450.00", "$1,450"),
            ("5th day", "6th day"),
            ("48 hours", "48 days"),
            ("March 31, 2031", "March 30, 2031"),
            ("March 31, 2031", "May 31, 2031"),
            ("March 31, 2031", "March 31, 2032"),
            ("shall not sublease", "shall sublease"),
            ("shall not sublease", "may not sublease"),
            ("without written", "with written"),
            ("written consent", "consent"),
            ("The Tenant shall pay", "The Landlord shall pay"),
            ("shall pay", "must pay"),
            ("may enter", "may not enter"),
        ] {
            let fake = LEASE.replace(from, to);
            let sentence = fake.split('\n').find(|s| !LEASE.contains(s)).unwrap();
            assert!(found(&[LEASE], sentence).is_empty(), "{from} -> {to}");
        }
    }

    #[test]
    fn a_quote_never_starts_or_ends_inside_a_number_or_a_word() {
        let text = "The deposit is 1,000,000 dollars. A fee of 1.5% applies. Terms are nonrefundable for the tenant's guests, 12-18 months long.";
        for fake in [
            "The deposit is 1,000",
            "The deposit is 1,000.",
            "The deposit is 1",
            "000 dollars. A fee",
            "A fee of 1.",
            "A fee of 1.5",
            "5% applies. Terms are",
            "refundable for the tenant's guests",
            "nonrefundable for the tenant",
            "s guests, 12-18 months",
            "the tenant's guests, 12-1",
            "18 months long",
            "guests, 1218 months",
        ] {
            assert!(found(&[text], fake).is_empty(), "{fake}");
        }
        assert!(!found(&[text], "A fee of 1.5% applies").is_empty());
    }

    #[test]
    fn a_quote_too_short_to_prove_anything_is_not_confirmed() {
        for q in ["", "  ", "...", "Tenant", "the premises", "- , ;"] {
            assert!(found(&[LEASE], q).is_empty(), "{q:?}");
        }
    }

    #[test]
    fn a_quote_runs_over_a_page_edge_with_header_footer_and_page_number() {
        let page = |n: usize, body: &str| format!("Example Lease Agreement\nVersion of June 2\n{body}\nInitials\n{n}");
        let texts = [
            page(1, "Section 1. The Tenant shall return the keys and all ac-"),
            page(2, "cess cards within\n30"),
            page(3, "days after the end of the term."),
            page(4, "Section 4. Other text."),
        ];
        let pages: Vec<&str> = texts.iter().map(String::as_str).collect();
        let hit = found(&pages, "The Tenant shall return the keys and all access cards within 30 days after the end of the term.");
        let want = vec![(1, "The Tenant shall return the keys and all ac"), (2, "cess cards within\n30"), (3, "days after the end of the term")];
        assert_eq!(hit, want);
        assert!(found(&pages, "access cards within days after the end").is_empty(), "the 30 is not a page number");
        assert_eq!(found(&pages, "Example Lease Agreement Version of June 2").len(), 1, "a running line can be quoted too");
    }

    #[test]
    fn numbers_and_lines_that_belong_to_the_contract_are_not_taken_for_page_numbers() {
        assert!(edge_lines(&["Notice of\n30", "days is due."])[0].is_empty());
        assert!(edge_lines(&["Rent for the year is\n1", "2 weeks later"]).iter().all(Vec::is_empty));
        let table = ["Monthly rent 900\nyear one", "Monthly rent 900\nyear two", "Monthly rent 950\nyear three"];
        assert!(edge_lines(&table).iter().all(Vec::is_empty), "two of three pages is not enough");
        let numbered = ["1.1 The Tenant pays.\na b", "1.1 The Tenant pays.\nc d", "1.1 The Tenant pays.\ne f"];
        assert!(edge_lines(&numbered).iter().all(Vec::is_empty));
        assert_eq!(edge_lines(&["Text.\n- 1 -", "Text.\n- 2 -"])[1].len(), 1);
        assert_eq!(edge_lines(&["Text.\nPage 3 of 9"])[0].len(), 1);
    }

    #[test]
    fn an_empty_contract_confirms_nothing() {
        assert!(found(&[], "The Tenant shall pay").is_empty());
        assert!(found(&["", ""], "The Tenant shall pay").is_empty());
    }
}
