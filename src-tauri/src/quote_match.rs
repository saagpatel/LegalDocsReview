//! Is this quote really in the contract, and where?
//!
//! No dependencies and nothing from the rest of the app. The contract is given as pages; the
//! answer is the byte ranges of the original page text that hold the quote, and the words of the
//! same sentence that the quote leaves out.
//!
//! Both sides are folded first: case, the shape of quotation marks and dashes, ligatures, bullets
//! and white space do not count. A hyphen counts, except at a line end, where nobody can tell
//! whether it belongs to the word. Every folded character remembers where it came from. Then the
//! quote must stand in the contract word for word, and it may not cut a word or a number in two.

/// A quote of fewer words than this proves nothing and is not looked for.
const MIN_WORDS: usize = 3;
/// At most this many words of the rest of the sentence are given on each side.
const REST_WORDS: usize = 12;

/// In folded text: a hyphen at a line end, which may or may not belong to the word.
const LINE_HYPHEN: char = '\u{1}';
/// In folded text: a space that may or may not be there ("and/ or", "$ 5", "12- 18").
const MAYBE_SPACE: char = '\u{2}';
const SOFT_HYPHEN: char = '\u{00AD}';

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

#[derive(Debug, PartialEq)]
pub struct Place {
    /// One span per page the quote touches.
    pub spans: Vec<Span>,
    /// The same words stand in at least one more place.
    pub several: bool,
    /// The words of the same sentence before and after the quote, if it leaves some out.
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Lookup {
    Found(Place),
    /// Too few words to prove anything, so it was not looked for.
    TooShort,
    Missing,
}

/// Where a folded character came from: page index and byte range.
#[derive(Clone, Copy, PartialEq)]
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
    text: Folded,
}

impl<'a> Contract<'a> {
    pub fn new(pages: Vec<PageText<'a>>) -> Self {
        let text = fold_pages(&pages.iter().map(|p| p.text).collect::<Vec<_>>());
        Self { pages, text }
    }

    pub fn find(&self, quote: &str) -> Lookup {
        let quote = fold_quote(quote);
        let words = quote.split(|c| *c == ' ').filter(|w| w.iter().any(|c| c.is_alphanumeric())).count();
        if words < MIN_WORDS {
            return Lookup::TooShort;
        }
        let mut places = (0..self.text.chars.len()).filter_map(|start| Some((start, stands_at(&self.text.chars, start, &quote)?)));
        let Some((start, end)) = places.next() else { return Lookup::Missing };
        Lookup::Found(Place { spans: self.spans(start, end), several: places.next().is_some(), before: self.before(start), after: self.after(end) })
    }

    fn spans(&self, start: usize, end: usize) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        let mut last_page = None;
        for (c, o) in self.text.chars[start..end].iter().zip(&self.text.origin[start..end]) {
            if matches!(*c, ' ' | MAYBE_SPACE) {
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

    /// The words from one place to another as the contract writes them.
    fn words(&self, start: usize, end: usize) -> Vec<String> {
        let mut out = String::new();
        let mut last = None;
        for (c, o) in self.text.chars[start..end].iter().zip(&self.text.origin[start..end]) {
            if *c == ' ' {
                out.push(' ');
            } else if !matches!(*c, LINE_HYPHEN | MAYBE_SPACE) && last != Some(*o) {
                out.push_str(&self.pages[o.page].text[o.start..o.end]);
            }
            last = Some(*o);
        }
        out.split_whitespace().map(str::to_string).collect()
    }

    /// True when a sentence ends just before `at`: a full stop, and what follows does not go on in
    /// small letters (so "Acme Inc. shall" is one sentence).
    fn sentence_ends_before(&self, at: usize) -> bool {
        let chars = &self.text.chars;
        let mark = |c: &&char| matches!(**c, ' ' | '\'' | '"' | '(' | ')');
        let stop = chars[..at].iter().rev().find(|c| !mark(c));
        let next = (at..chars.len()).find(|&i| !mark(&&chars[i]));
        // "(a) No pets" opens a sentence although its letter is small.
        let small = next.filter(|i| *i == 0 || chars[i - 1] != '(').is_some_and(|i| {
            let o = self.text.origin[i];
            self.pages[o.page].text[o.start..o.end].chars().any(char::is_lowercase)
        });
        stop.is_none_or(|c| matches!(c, '.' | '!' | '?')) && !small
    }

    fn before(&self, start: usize) -> Option<String> {
        let word_start = |i: &usize| *i == 0 || self.text.chars[i - 1] == ' ';
        let from = (0..=start).rev().filter(word_start).find(|&i| self.sentence_ends_before(i)).unwrap_or(0);
        let words = self.words(from, start);
        // The number of the paragraph is no part of the sentence.
        if words.iter().all(|w| is_paragraph_number(w)) {
            return None;
        }
        let skipped = words.len().saturating_sub(REST_WORDS);
        Some(format!("{}{}", if skipped > 0 { "... " } else { "" }, words[skipped..].join(" ")))
    }

    fn after(&self, end: usize) -> Option<String> {
        let chars = &self.text.chars;
        let to = (end..chars.len()).find(|&i| {
            matches!(chars[i], '.' | '!' | '?')
                && chars[i + 1..].iter().find(|c| !matches!(c, '\'' | '"' | ')')).is_none_or(|c| *c == ' ')
                && self.sentence_ends_before(i + 1)
        });
        let words = self.words(end, to.unwrap_or(chars.len()));
        if !words.iter().any(|w| w.contains(char::is_alphanumeric)) {
            return None;
        }
        let shown = words.len().min(REST_WORDS);
        Some(format!("{}{}", words[..shown].join(" "), if shown < words.len() { " ..." } else { "" }))
    }
}

/// "5.2", "(a)", "Section 4."
fn is_paragraph_number(word: &str) -> bool {
    let core = word.trim_matches(|c: char| !c.is_alphanumeric());
    core.chars().all(|c| c.is_ascii_digit() || c == '.')
        || (core.len() <= 3 && word.ends_with(')'))
        || matches!(core.to_lowercase().as_str(), "section" | "article")
}

/// Letters with an accent, taken apart: a PDF may hold either form, and "Müller" is not "Muller".
const ACCENTS: &[(char, &str, &str)] = &[
    ('\u{0300}', "àèìòù", "aeiou"),
    ('\u{0301}', "áéíóúýćńśźĺŕ", "aeiouycnszlr"),
    ('\u{0302}', "âêîôûĉĝĥĵŝŵŷ", "aeioucghjswy"),
    ('\u{0303}', "ãñõĩũ", "anoiu"),
    ('\u{0304}', "āēīōū", "aeiou"),
    ('\u{0306}', "ăĕğĭŏŭ", "aegiou"),
    ('\u{0307}', "ċėġż", "cegz"),
    ('\u{0308}', "äëïöüÿ", "aeiouy"),
    ('\u{030A}', "åů", "au"),
    ('\u{030B}', "őű", "ou"),
    ('\u{030C}', "čďěňřšťž", "cdenrstz"),
    ('\u{0327}', "çşţģķļņŗ", "cstgklnr"),
    ('\u{0328}', "ąęįų", "aeiu"),
];

fn is_accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}')
}

fn fold_char(c: char, out: &mut Vec<char>) {
    match c {
        'ﬁ' => out.extend(['f', 'i']),
        'ﬂ' => out.extend(['f', 'l']),
        'ﬀ' => out.extend(['f', 'f']),
        'ﬃ' => out.extend(['f', 'f', 'i']),
        'ﬄ' => out.extend(['f', 'f', 'l']),
        'ﬅ' | 'ﬆ' => out.extend(['s', 't']),
        '\u{2018}'..='\u{201B}' | '\u{2032}' | '\u{00B4}' | '`' => out.push('\''),
        '\u{201C}'..='\u{201F}' | '\u{2033}' | '«' | '»' => out.push('"'),
        '\u{2010}'..='\u{2013}' | '\u{2212}' => out.push('-'),
        // A long dash parts two phrases, so it never glues two words together.
        '\u{2014}' | '\u{2015}' => out.extend([' ', '-', ' ']),
        '•' | '‣' | '◦' | '●' | '▪' | '■' | '○' => out.push(' '),
        '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' => {}
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
        c if c.is_whitespace() => out.push(' '),
        c => {
            for c in c.to_lowercase() {
                let split = ACCENTS.iter().find_map(|(accent, with, without)| {
                    let at = with.chars().position(|w| w == c)?;
                    Some([without.chars().nth(at)?, *accent])
                });
                match split {
                    Some(parts) => out.extend(parts),
                    None => out.push(c),
                }
            }
        }
    }
}

fn fold_pages(pages: &[&str]) -> Folded {
    let mut raw: Vec<(char, Origin)> = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    for (page, text) in pages.iter().enumerate() {
        for (start, c) in text.char_indices() {
            buf.clear();
            fold_char(c, &mut buf);
            let origin = Origin { page, start, end: start + c.len_utf8() };
            raw.extend(buf.iter().map(|f| (*f, origin)));
        }
        raw.push(('\n', Origin { page, start: text.len(), end: text.len() }));
    }

    let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphabetic() || is_accent(c));
    let blank_to = |from: usize| from + raw[from..].iter().take_while(|r| r.0 == ' ' || r.0 == '\n').count();
    let mut out = Folded { chars: Vec::with_capacity(raw.len()), origin: Vec::with_capacity(raw.len()) };
    let mut i = 0;
    while i < raw.len() {
        let (c, origin) = raw[i];
        let previous = out.chars.last().copied();
        let end = blank_to(if c == '-' || c == SOFT_HYPHEN { i + 1 } else { i });
        let over_a_line = raw[i..end].iter().any(|r| r.0 == '\n');
        let mut next = i + 1;
        let folded = match c {
            ' ' | '\n' => {
                next = end;
                match previous {
                    None => None,
                    _ if end == raw.len() => None,
                    Some('$' | '€' | '£' | '¥') => Some(MAYBE_SPACE),
                    Some('-' | '/') if over_a_line => Some(MAYBE_SPACE),
                    _ => Some(' '),
                }
            }
            '-' | SOFT_HYPHEN if over_a_line && letter(previous) && letter(raw.get(end).map(|r| r.0)) => {
                next = end;
                Some(LINE_HYPHEN)
            }
            SOFT_HYPHEN => None,
            // A model writes the inner marks of a quote as single ones. After a digit it is an inch.
            '"' if !previous.is_some_and(|p| p.is_ascii_digit()) => Some('\''),
            c => Some(c),
        };
        if let Some(folded) = folded {
            out.chars.push(folded);
            out.origin.push(origin);
        }
        i = next;
    }
    out
}

/// The folded quote without what a model puts around it: quotation marks, dots, a closing stop, and
/// the `[Page 3]` lines this app itself adds to the text the model reads.
fn fold_quote(quote: &str) -> Vec<char> {
    let mut quote = quote.replace('…', "...");
    let mut from = 0;
    while let Some(at) = quote[from..].find("[Page ").map(|at| from + at) {
        let digits = quote[at + 6..].chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && quote[at + 6 + digits..].starts_with(']') {
            quote.replace_range(at..at + 7 + digits, "\n");
        }
        from = at + 1;
    }
    let folded = fold_pages(&[&quote]).chars;
    let start = folded.iter().take_while(|c| matches!(c, '\'' | '"' | ' ')).count();
    let start = start + if folded[start..].starts_with(&['.', '.', '.']) { 3 } else { 0 };
    let rest = &folded[start..];
    let start = rest.iter().take_while(|c| **c == ' ').count();
    let end = rest.iter().rev().take_while(|c| matches!(c, '\'' | '"' | ' ' | '.' | ',' | ';' | ':')).count();
    rest[start.min(rest.len() - end)..rest.len() - end].to_vec()
}

/// Where the quote ends if it stands at `start` and cuts no word or number, otherwise `None`.
fn stands_at(text: &[char], start: usize, quote: &[char]) -> Option<usize> {
    let (mut i, mut q) = (start, 0);
    while q < quote.len() {
        let (a, b) = (*text.get(i)?, quote[q]);
        let same = a == b || matches!((a, b), (LINE_HYPHEN, '-') | ('-', LINE_HYPHEN) | (MAYBE_SPACE, ' ') | (' ', MAYBE_SPACE));
        if same {
            i += 1;
            q += 1;
        } else if i > start && matches!(a, LINE_HYPHEN | MAYBE_SPACE) {
            i += 1;
        } else if matches!(b, LINE_HYPHEN | MAYBE_SPACE) {
            q += 1;
        } else {
            return None;
        }
    }
    (!cuts(text, start) && !cuts(text, i)).then_some(i)
}

/// True when a cut before `at` would fall inside a word, a number or an amount.
fn cuts(text: &[char], at: usize) -> bool {
    if at == 0 || at >= text.len() {
        return false;
    }
    let get = |i: Option<usize>| i.and_then(|i| text.get(i)).copied().unwrap_or(' ');
    let (a, b) = (text[at - 1], text[at]);
    let (before, after) = (get(at.checked_sub(2)), get(Some(at + 1)));
    let digit = |c: char| c.is_ascii_digit();
    let letter = |c: char| c.is_alphabetic() || is_accent(c);
    let word = |c: char| c.is_alphanumeric() || is_accent(c);
    let in_number = |c: char| matches!(c, ',' | '.' | '/' | ':' | '-' | '\'' | ' ');
    let in_word = |c: char| matches!(c, '\'' | '-');
    // Three digits on their own, as in the second half of "1,000, 000".
    let group = |i: usize| (i..i + 3).all(|i| digit(get(Some(i)))) && !word(get(Some(i + 3)));
    let next_word = |i: usize| text[i..].iter().take_while(|c| word(**c)).collect::<String>();
    let scale = |i: usize| matches!(next_word(i).as_str(), "hundred" | "thousand" | "million" | "billion" | "trillion");

    let hidden = |c: char| matches!(c, LINE_HYPHEN | MAYBE_SPACE);
    hidden(a)
        || hidden(b)
        || (word(a) && word(b))
        || (letter(a) && in_word(b) && letter(after))
        || (letter(before) && in_word(a) && letter(b))
        || (digit(a) && in_number(b) && digit(after))
        || (digit(before) && in_number(a) && digit(b))
        || matches!(a, '$' | '€' | '£' | '¥')
        || (matches!(a, '.' | '-') && digit(b))
        || (digit(a) && b == '%')
        || (digit(a) && b == ' ' && matches!(next_word(at + 1).as_str(), "percent" | "per"))
        || (digit(a) && b == ',' && after == ' ' && group(at + 2))
        || (a == ' ' && before == ',' && digit(get(at.checked_sub(3))) && group(at))
        || (word(a) && b == ' ' && scale(at + 1))
        || (a == ' ' && word(before) && scale(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(pages: &[&str], quote: &str) -> Option<Place> {
        let list = pages.iter().enumerate().map(|(i, text)| PageText { page: i as u32 + 1, text }).collect();
        match Contract::new(list).find(quote) {
            Lookup::Found(place) => Some(place),
            _ => None,
        }
    }

    fn found<'a>(pages: &[&'a str], quote: &str) -> Vec<(u32, &'a str)> {
        let spans = place(pages, quote).map(|p| p.spans).unwrap_or_default();
        spans.into_iter().map(|s| (s.page, &pages[s.page as usize - 1][s.start..s.end])).collect()
    }

    const LEASE: &str = "5.2 Rent. The Tenant shall pay monthly rent of $1,450.00 on the 5th day of each month.\n\
        The Tenant shall not sublease the premises without written consent of the Landlord.\n\
        The Landlord may enter on 48 hours notice. The term ends on March 31, 2031.";

    /// Each quote stands in the text next to it, written another way.
    #[test]
    fn the_same_words_in_another_shape_are_found() {
        for (text, quote) in [
            (LEASE, "The Tenant shall not sublease the premises"),
            ("the “Premises” means  the\n  o\u{FB03}ce on the \u{FB01}rst \u{FB02}oor", "The 'premises' means the office on the first floor"),
            ("kept in good con-\ndition — and the Tenant's parking", "“kept in good condition — and the tenant’s parking.”"),
            ("a long-\nterm lease of the unit", "a long-term lease of the unit"),
            ("shall main\u{AD}tain the pre\u{AD}\nmises", "shall maintain the premises"),
            ("a term of 12-\n18 months and/\nor a fee", "a term of 12-18 months and/or a fee"),
            ("a fee of $ 1,450 a month", "a fee of $1,450 a month"),
            ("The Tenant shall:\n• pay the rent\n• keep the peace", "The Tenant shall: pay the rent keep the peace"),
            ("owed to Mu\u{308}ller and Dvor\u{30C}a\u{301}k", "owed to Müller and Dvořák"),
            (LEASE, "...The Landlord may enter on 48 hours notice…"),
        ] {
            assert_eq!(found(&[text], quote).len(), 1, "{quote}");
        }
        assert_eq!(found(&[LEASE], "The Tenant shall not sublease"), vec![(1, "The Tenant shall not sublease")]);
        let split = ["The keys and all ac-", "cess cards go back."];
        assert_eq!(found(&split, "all ac-\n[Page 2]\ncess cards go"), vec![(1, "all ac-"), (2, "cess cards go")]);
    }

    /// What decides about a contract: a number, a date, a may, a shall, a must, a not, a name.
    #[test]
    fn a_changed_or_dropped_word_is_not_found() {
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
            ("sublease", "sub-lease"),
        ] {
            let fake = LEASE.replace(from, to);
            let sentence = fake.split('\n').find(|s| !LEASE.contains(s)).unwrap();
            assert_eq!(found(&[LEASE], sentence), vec![], "{from} -> {to}");
        }
        for (text, fake) in [
            ("The Landlord may re-lease the Premises.", "The Landlord may release the Premises"),
            ("The Tenant may resign the lease.", "The Tenant may re-sign the lease"),
            ("owed to Müller and sons", "owed to Muller and sons"),
        ] {
            assert_eq!(found(&[text], fake), vec![], "{fake}");
        }
    }

    #[test]
    fn a_quote_never_cuts_a_word_a_number_or_an_amount() {
        for (text, fakes) in [
            ("The deposit is 1,000,000 dollars.", vec!["The deposit is 1,000", "The deposit is 1.", "000 dollars are due", "deposit is 1,000,"]),
            ("A late fee of 1.5% applies here.", vec!["late fee of 1.", "late fee of 1.5", "5% applies here"]),
            ("A late fee of .5% applies here.", vec!["5% applies here"]),
            ("It is capped at $5 million a year.", vec!["is capped at $5.", "is capped at $", "million a year"]),
            ("It is capped at five hundred dollars.", vec!["is capped at five", "hundred dollars. It"]),
            ("The price is EUR 250 000 net.", vec!["price is EUR 250", "000 net of tax"]),
            ("The price is EUR 250\u{A0}000 net.", vec!["price is EUR 250"]),
            ("The price is CHF 1'000'000 net.", vec!["price is CHF 1", "price is CHF 1'000", "000 net of"]),
            ("The price is 1,000,\n000 dollars net.", vec!["The price is 1,000", "000 dollars net"]),
            ("The rate is 5 percent a year.", vec!["The rate is 5"]),
            ("The fee is nonrefundable for the tenant's guests.", vec!["refundable for the tenant's guests", "nonrefundable for the tenant", "s guests are here"]),
            ("A term of 12-18 months, self-insured.", vec!["A term of 12", "18 months, self-insured", "12-18 months, self", "A term of 1218 months"]),
            ("The ten-\nant pays the rent-\nal fee.", vec!["ant pays the rental", "tenant pays the rent"]),
            ("A term of thirty-five days.", vec!["A term of thirty"]),
        ] {
            for fake in fakes {
                assert_eq!(found(&[text], fake), vec![], "{fake:?} from {text:?}");
            }
        }
        assert_eq!(found(&["It ends in 2027, 30 days later."], "It ends in 2027").len(), 1);
    }

    #[test]
    fn a_short_quote_is_not_looked_for() {
        let contract = Contract::new(vec![PageText { page: 1, text: LEASE }]);
        for q in ["", "  ", "...", "Tenant", "the premises", "- , ;", "“…”"] {
            assert_eq!(contract.find(q), Lookup::TooShort, "{q:?}");
        }
        assert_eq!(contract.find("The Tenant flies"), Lookup::Missing);
        assert_eq!(Contract::new(vec![]).find("The Tenant shall pay"), Lookup::Missing);
    }

    #[test]
    fn the_words_a_quote_leaves_out_of_its_sentence_are_given() {
        let rest = |text: &str, quote: &str| place(&[text], quote).map(|p| (p.before, p.after)).unwrap();
        let some = |s: &str| Some(s.to_string());
        assert_eq!(rest("The Tenant shall not pay the taxes on land.", "pay the taxes on land."), (some("The Tenant shall not"), None));
        assert_eq!(rest(LEASE, "The Tenant shall not sublease the premises"), (None, some("without written consent of the Landlord")));
        assert_eq!(rest(LEASE, "The Landlord may enter on 48 hours notice."), (None, None));
        assert_eq!(rest("1.1 It ends. 1.2 The rent is due. (a) No pets are allowed.", "The rent is due"), (None, None));
        assert_eq!(rest("The Tenant shall not: (a) keep any pets; (b) smoke.", "keep any pets"), (some("The Tenant shall not: (a)"), some("; (b) smoke")));
        assert_eq!(rest("Acme Inc. shall pay all costs.", "shall pay all costs").0, some("Acme Inc."));
        let long = format!("It is agreed {}that the rent is due.", "and also agreed ".repeat(9));
        assert!(rest(&long, "the rent is due").0.unwrap().starts_with("... "));
        assert!(place(&["No pets are allowed. No pets are allowed."], "No pets are allowed").unwrap().several);
        assert!(!place(&[LEASE], "The term ends on March 31, 2031").unwrap().several);
    }
}
