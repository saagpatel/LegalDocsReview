//! Is this quote really in the contract, and where?
//!
//! No dependencies and nothing from the rest of the app. The contract is given as pages; the
//! answer is the byte ranges of the original page text that hold the quote, and the words that stand
//! just before and after it.
//!
//! Both sides are folded first: case, the shape of quotation marks and dashes, ligatures, bullets
//! and white space do not count. A hyphen counts, except at a line end, where nobody can tell
//! whether it belongs to the word. Every folded character remembers where it came from. Then the
//! quote must stand in the contract word for word, and it may not cut a word or a number in two.

/// A quote of fewer words than this proves nothing and is not looked for.
const MIN_WORDS: usize = 3;
/// At most this many words are given on each side of the quote.
const WORDS_AROUND: usize = 12;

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
    /// The words just before and after the quote. `None` at the clear start or end of a paragraph.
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

    /// The contract's own characters at a place of the folded text.
    fn original(&self, at: usize) -> &str {
        let o = self.text.origin[at];
        &self.pages[o.page].text[o.start..o.end]
    }

    /// The words from one place to another as the contract writes them.
    fn words(&self, start: usize, end: usize) -> Vec<String> {
        let mut out = String::new();
        for at in start..end {
            let c = self.text.chars[at];
            if matches!(c, ' ' | MAYBE_SPACE) {
                out.push(' ');
            } else if at == start || self.text.origin[at] != self.text.origin[at - 1] {
                out.push_str(self.original(at));
            }
            if c == LINE_HYPHEN {
                out.push(' ');
            }
        }
        out.split_whitespace().map(str::to_string).collect()
    }

    /// True when a line or a page ends between two places of the folded text.
    fn line_ends_between(&self, a: usize, b: usize) -> bool {
        let (a, b) = (self.text.origin[a], self.text.origin[b]);
        a.page != b.page || self.pages[a.page].text[a.end..b.start].contains('\n')
    }

    /// True when `at` clearly starts a paragraph (or ends one): the line before ends a sentence with
    /// a plain word, and the next line opens with a capital letter, with or without a number like
    /// "5.1". An abbreviation, a number or a list item such as "(b)" is not clear.
    fn paragraph_breaks_at(&self, at: usize) -> bool {
        let chars = &self.text.chars;
        let mark = |c: char| matches!(c, ' ' | '\'' | '"');
        let Some(last) = (0..at).rev().find(|&i| !mark(chars[i])) else { return true };
        let Some(next) = (at..chars.len()).find(|&i| !mark(chars[i])) else { return true };
        if !matches!(chars[last], '.' | '!' | '?') || !self.line_ends_between(last, next) {
            return false;
        }
        let line: Vec<String> = self.words(next, (next + 40).min(chars.len()));
        let opens = line.iter().find(|w| !is_number(w)).is_some_and(|w| w.starts_with(char::is_uppercase));
        let from = chars[..last].iter().rposition(|c| !c.is_alphanumeric()).map_or(0, |i| i + 1);
        let word: String = chars[from..last].iter().collect();
        opens && word.len() > 4 && word.chars().all(char::is_alphabetic) && !matches!(word.as_str(), "assoc" | "approx")
    }

    fn before(&self, start: usize) -> Option<String> {
        // The paragraph's own number may stand between its start and the quote.
        let word_start = |at: usize| self.text.chars[..at.saturating_sub(1)].iter().rposition(|c| *c == ' ').map_or(0, |i| i + 1);
        let number = word_start(start);
        let after_number = start > 0 && self.words(number, start).iter().all(|w| is_number(w));
        if self.paragraph_breaks_at(start) || (after_number && self.paragraph_breaks_at(number)) {
            return None;
        }
        let mut from = start;
        for _ in 0..WORDS_AROUND {
            from = word_start(from);
        }
        Some(self.words(from, start).join(" ")).filter(|w| !w.is_empty())
    }

    fn after(&self, end: usize) -> Option<String> {
        let chars = &self.text.chars;
        let rest = end + chars[end..].iter().take_while(|c| matches!(c, '.' | '!' | '?' | '\'' | '"')).count();
        if self.paragraph_breaks_at(rest) {
            return None;
        }
        let words = self.words(end, chars.len().min(end + 40 * WORDS_AROUND));
        Some(words[..words.len().min(WORDS_AROUND)].join(" ")).filter(|w| w.contains(char::is_alphanumeric))
    }
}

/// "5.", "5.1" or "5.1.2", as a paragraph number is written.
fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.') && word.chars().all(|c| c.is_ascii_digit() || c == '.')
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
    // Whether a quotation mark is open, which tells a closing one after a digit from an inch.
    let mut open = false;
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
            // A model writes the inner marks of a quote as single ones.
            '"' if open || !previous.is_some_and(|p| p.is_ascii_digit()) => {
                open = previous.is_none_or(|p| matches!(p, ' ' | '('));
                Some('\'')
            }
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

    let amount = |c: char| matches!(c, '$' | '€' | '£' | '¥');
    // The character a possible space stands behind, and the one in front of it.
    let far_before = get(at.checked_sub(3));

    a == LINE_HYPHEN
        || b == LINE_HYPHEN
        || (a == MAYBE_SPACE && digit(b) && digit(far_before))
        || (b == MAYBE_SPACE && digit(after) && if amount(a) { !digit(before) && !digit(far_before) } else { digit(before) })
        || (amount(a) && digit(b))
        || (word(a) && word(b))
        || (letter(a) && in_word(b) && letter(after))
        || (letter(before) && in_word(a) && letter(b))
        || (digit(a) && in_number(b) && digit(after))
        || (digit(before) && in_number(a) && digit(b))
        || (matches!(a, '.' | '-') && digit(b))
        || (digit(a) && b == '%')
        || (digit(a) && b == ' ' && (next_word(at + 1) == "percent" || text[at..].starts_with(&[' ', 'p', 'e', 'r', ' ', 'c', 'e', 'n', 't'])))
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
            ("see the “Lease 2024” and pay", "see the 'Lease 2024' and pay"),
            ("The rent is $500 per month here", "The rent is $500"),
            ("a fee of 250 €\nThe Tenant shall pay it", "The Tenant shall pay it"),
            ("a fee of 250 €\n5.2 The Tenant pays", "a fee of 250 €"),
            ("all rooms -\nthe hall as well", "the hall as well"),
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
            ("The rate is 5 per cent a year.", vec!["The rate is 5"]),
            ("A pipe of 5\" is used.", vec!["A pipe of 5' is used"]),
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

    /// A quote can leave out a "not" or an exception, so the words around it are always given,
    /// except where a paragraph clearly starts or ends.
    #[test]
    fn the_words_just_before_and_after_a_quote_are_given() {
        for (text, quote, before, after) in [
            ("The Tenant shall not pay the taxes on land.", "pay the taxes on land.", "The Tenant shall not", ""),
            ("The Tenant shall not, under Sec. 4.2, pay the taxes on land.", "pay the taxes on land", "The Tenant shall not, under Sec. 4.2,", ""),
            ("The Tenant shall not, under Sec.\n4.2 Pay the taxes on land.", "Pay the taxes on land", "The Tenant shall not, under Sec. 4.2", ""),
            ("The Tenant shall not:\n(a) smoke indoors;\n(b) sublet the whole flat.\n(c) Keep pets.", "sublet the whole flat", "The Tenant shall not: (a) smoke indoors; (b)", ". (c) Keep pets."),
            ("The Tenant may sublet, subject to Sec. 4.2 and only with consent.", "The Tenant may sublet", "", ", subject to Sec. 4.2 and only with consent."),
            ("5. RENT\n5.1 The Tenant shall pay rent.\n5.2 The rent is due monthly.", "The Tenant shall pay rent.", "5. RENT 5.1", ". 5.2 The rent is due monthly."),
            ("5.1 The Tenant shall pay every month.\n5.2 The rent is due early.\n5.3 No pets are allowed.", "The rent is due early.", "", ""),
            ("a fee of €\u{A0}250 per month for the long-\nterm lease of the unit", "lease of the unit", "a fee of € 250 per month for the long- term", ""),
        ] {
            let place = place(&[text], quote).unwrap_or_else(|| panic!("{quote}"));
            assert_eq!((place.before.as_deref().unwrap_or(""), place.after.as_deref().unwrap_or("")), (before, after), "{quote}");
        }
        let long = format!("It is agreed {}that the rent is due.", "and also agreed ".repeat(9));
        assert_eq!(place(&[&long], "the rent is due").unwrap().before.unwrap().split(' ').count(), WORDS_AROUND);
        assert!(place(&["No pets are allowed. No pets are allowed."], "No pets are allowed").unwrap().several);
        assert!(!place(&[LEASE], "The term ends on March 31, 2031").unwrap().several);
    }
}
