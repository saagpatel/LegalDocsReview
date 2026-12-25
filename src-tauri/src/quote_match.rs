//! Is this quote really in the contract, and where?
//!
//! No dependencies and nothing from the rest of the app. The contract is given as pages; the
//! answer is the byte ranges of the original page text that hold the quote, and the words that stand
//! just before and after it.
//!
//! Both sides are folded first: case, the shape of quotation marks and dashes, ligatures, bullets
//! and white space do not count. A circle or square that may be a tick mark does. A hyphen counts, except at a line end, where nobody can tell
//! whether it belongs to the word. Every folded character remembers where it came from. Then the
//! quote must stand in the contract word for word, and it may not cut a word or a number in two.
//!
//! A quote may run over a page edge. Then running headers, footers and page numbers between its two
//! halves are skipped, and the answer names every line that was skipped.

/// A quote of fewer words than this proves nothing and is not looked for.
const MIN_WORDS: usize = 3;
/// At most this many words are given on each side of the quote.
const WORDS_AROUND: usize = 12;

/// In folded text: a hyphen at a line end, which may or may not belong to the word.
const LINE_HYPHEN: char = '\u{1}';
/// In folded text: a space that may or may not be there ("and/ or", "$ 5", "12- 18").
const MAYBE_SPACE: char = '\u{2}';
const SOFT_HYPHEN: char = '\u{00AD}';
/// Marks that may say which of several lines holds: "○ Landlord ● Tenant" says who pays.
/// The private ones are the boxes and ticks of the Wingdings font.
const TICKS: &[char] = &[
    '○', '◯', '□', '☐', '◻', '❏', '❑', '❐', '❒', '▢', '⬜', '⚪', '🔲', '🔳', '\u{F0A8}', '\u{F06F}', '\u{F071}', '●', '■', '◉', '⦿', '⬤', '◼', '⬛', '⚫', '☑',
    '☒', '✅', '❎', '❌', '✓', '✔', '✗', '✘', '✖', '✕', '🗸', '🗵', '⊠', '⊗', '⊙', '🗹', '🗷', '\u{F0FB}', '\u{F0FC}', '\u{F0FD}', '\u{F0FE}',
];
/// The open ones among them come first.
const OPEN: usize = 17;

/// Whether an item of a list starts here: at the start of a line, or behind a bullet or a number such
/// as "2.", "3.1", "(a)" or "iv)".
fn starts_an_item(before: &str) -> bool {
    let before = before.trim();
    let number = before.trim_start_matches('(').trim_end_matches(['.', ')']);
    let counts = |part: &str| match part.chars().count() {
        0 => false,
        1 => part.chars().all(|c| c.is_ascii_alphanumeric()),
        n => n < 5 && (part.chars().all(|c| c.is_ascii_digit()) || part.to_lowercase().chars().all(|c| "ivxlc".contains(c))),
    };
    before.is_empty()
        || matches!(before, "•" | "-" | "*" | "·" | "▪" | "◦" | "\u{2013}" | "\u{F0B7}")
        || ((number.len() < before.len() || number.contains('.')) && number.split('.').all(counts))
}

/// What one contract uses as tick marks.
#[derive(Clone, Copy, Default)]
struct Marks {
    /// It holds a mark that may stand for "not chosen".
    open: bool,
    /// "(x)" is a mark, not the tenth point of a list and not half of "(x) this and (y) that".
    round_x: bool,
}

impl Marks {
    fn of(pages: &[&str]) -> Self {
        let holds = |what: &str| pages.iter().any(|text| text.to_lowercase().contains(what));
        let with_x = Marks { open: false, round_x: true };
        let is_empty_round = |line: &str, (from, to): (usize, usize)| line[from..to].starts_with('(') && !line[from..to].contains(['x', 'X']);
        let mut lines = pages.iter().flat_map(|text| text.split('\n'));
        let empty_round = lines.any(|line| with_x.in_line(line).iter().any(|mark| is_empty_round(line, *mark)));
        let marks = Marks { open: false, round_x: empty_round || !(holds("(ix)") || holds("(y)")) };
        let is_open = |line: &str, (from, to): (usize, usize)| {
            let mark = &line[from..to];
            let empty = |close: char| mark[1..].split(close).next().is_some_and(|inside| inside.trim_matches(|c: char| c.is_whitespace() || c == '_').is_empty());
            mark.starts_with(&TICKS[..OPEN]) || (mark.starts_with('[') && empty(']')) || (mark.starts_with('(') && empty(')'))
        };
        let open = pages.iter().flat_map(|text| text.split('\n')).any(|line| marks.in_line(line).iter().any(|mark| is_open(line, *mark)));
        Marks { open, ..marks }
    }

    /// Brackets that may be tick marks, as byte ranges: with nothing, spaces or an x in them. A short
    /// line may be there, too. A long one is a blank to fill in.
    fn brackets(self, line: &str) -> Vec<(usize, usize)> {
        let mark = |(from, bracket): (usize, &str)| {
            let inside = line[from + 1..].split([']', ')', '[', '(']).next()?;
            let to = from + 1 + inside.len();
            let round = bracket == "(";
            let closed = line[to..].starts_with(if round { ')' } else { ']' });
            let is_mark = match inside.trim_matches(|c: char| c.is_whitespace() || c == '_') {
                "" => inside.matches('_').count() < 3,
                "x" | "X" => !round || self.round_x,
                _ => false,
            };
            (closed && is_mark).then_some((from, to + 1))
        };
        line.match_indices(['[', '(']).filter_map(mark).collect()
    }

    /// The tick marks of a whole line, as byte ranges. A draft also has blanks to fill in, "[●]" or
    /// "within [ ] days". So a bullet in square brackets is none, and brackets are one only where an item
    /// starts, or in front of a word when the line holds another mark or a colon stands before them.
    fn in_line(self, line: &str) -> Vec<(usize, usize)> {
        const BLANK: [char; 5] = [' ', '●', '■', '⬤', '◼'];
        let is_blank = |at: usize, mark: &str| {
            BLANK.contains(&mark.chars().next().unwrap_or(' '))
                && line[..at].trim_end_matches(BLANK).ends_with('[')
                && line[at..].trim_start_matches(BLANK).starts_with(']')
        };
        let mut marks: Vec<(usize, usize)> = line.match_indices(TICKS).filter(|(at, mark)| !is_blank(*at, mark)).map(|(at, mark)| (at, at + mark.len())).collect();
        // "$[ ]" and "form()" are no marks either.
        let brackets: Vec<_> = self.brackets(line).into_iter().filter(|(from, _)| !line[..*from].ends_with(|c: char| !c.is_whitespace())).collect();
        let others = marks.len() + brackets.len() > 1;
        // "Fee: [ ] $500 [x] $900": one that holds an x shows that the others are marks, too.
        let chosen = others && brackets.iter().any(|(from, to)| line[*from..*to].contains(['x', 'X']));
        let counts = |(from, to): &(usize, usize)| {
            let before = line[..*from].trim_end();
            chosen || starts_an_item(before) || ((others || before.ends_with(':')) && line[*to..].trim_start().starts_with(char::is_alphabetic))
        };
        marks.extend(brackets.iter().copied().filter(counts));
        marks
    }

    /// The tick marks of a text. In a quote, which may be a part of a line, any such bracket is one.
    fn all(self, text: &str, is_quote: bool) -> Vec<(usize, usize)> {
        let mut at = 0;
        let mut all = Vec::new();
        for line in text.split('\n') {
            let mut marks = self.in_line(line);
            if is_quote {
                marks.extend(self.brackets(line));
            }
            all.extend(marks.into_iter().map(|(from, to)| (at + from, at + to)));
            at += line.len() + 1;
        }
        all.sort_unstable();
        all
    }
}

/// In folded text: a filled circle or square at the start of a line, in a contract without open
/// marks. There it is the bullet of a list, which a quote may leave out.
const LISTED: [(char, char); 2] = [('\u{3}', '●'), ('\u{4}', '■')];

/// A mark without the difference between the start of a line and its middle.
fn mark(c: char) -> char {
    LISTED.iter().find(|(listed, _)| *listed == c).map_or(c, |(_, plain)| *plain)
}

/// Marks belong to the words in front of them when the line ends with one and does not begin with one.
/// A field to sign may follow: "I agree ☐ Initials: ____".
fn marks_are_behind(line: &str, marks: &[(usize, usize)]) -> bool {
    let begins = marks.iter().any(|(from, _)| starts_an_item(&line[..*from]));
    let is_field = |rest: &str| {
        let mut words = rest.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
        let known = |word: &str| ["initial", "date", "sign", "name"].iter().any(|field| word.to_lowercase().starts_with(field));
        words.next().is_none_or(known) && (words.next().is_none() || rest.contains([':', '_']))
    };
    let ends = marks.iter().max().is_some_and(|(_, to)| is_field(&line[*to..]));
    ends && !begins
}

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
    /// The words just before and after the quote. `None` only at the start or end of the contract.
    pub before: Option<String>,
    pub after: Option<String>,
    /// Lines at a page edge that stand inside the quote and were skipped.
    pub skipped: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Lookup {
    Found(Place),
    /// The words stand there, but a tick mark beside them, which may say whether they hold, is not the
    /// same in the quote.
    OtherMark(Place),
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
    whole: Folded,
    edges: Vec<Vec<EdgeLine>>,
    without_edges: Folded,
    /// The same two texts without tick marks.
    bare: [Folded; 2],
    marks: Marks,
}

impl<'a> Contract<'a> {
    pub fn new(pages: Vec<PageText<'a>>) -> Self {
        let texts: Vec<&str> = pages.iter().map(|p| p.text).collect();
        // A repeated "$1,450.00" may be the end of a sentence, and a quote must not jump over it.
        let edges = edge_lines(&texts, false);
        let marks = Marks::of(&texts);
        let (whole, without_edges) = (fold_pages(&texts, &[], marks, false), fold_pages(&texts, &edges, marks, false));
        let bare = [fold_pages(&texts, &[], marks, true), fold_pages(&texts, &edges, marks, true)];
        Self { pages, whole, edges, without_edges, bare, marks }
    }

    pub fn find(&self, quote: &str) -> Lookup {
        let (with_marks, without) = (fold_quote(quote, self.marks, false), fold_quote(quote, self.marks, true));
        // The x of a mark is no word.
        let words = without.split(|c| *c == ' ').filter(|w| w.iter().any(|c| c.is_alphanumeric())).count();
        if words < MIN_WORDS {
            return Lookup::TooShort;
        }
        if let Some(place) = self.place([&self.whole, &self.without_edges], &with_marks, true) {
            return Lookup::Found(place);
        }
        let [whole, without_edges] = &self.bare;
        self.place([whole, without_edges], &without, false).map_or(Lookup::Missing, Lookup::OtherMark)
    }

    /// The first place of a quote in the whole text, or in the one without edge lines. With
    /// `marks_count` a place behind a tick mark that the quote leaves out is none.
    fn place(&self, texts: [&Folded; 2], quote: &[char], marks_count: bool) -> Option<Place> {
        // The first two places, each with where it starts in the contract.
        let look = |text: &Folded| -> Vec<((usize, usize), usize, usize)> {
            let places = (0..text.chars.len()).filter_map(|start| Some((start, stands_at(&text.chars, start, quote)?)));
            let places = places.filter(|(start, end)| !marks_count || !(self.leaves_out_a_tick(text, *start) || self.leaves_out_a_tick_behind(text, *end) || self.is_asked(text, *end)));
            places.map(|(start, end)| ((text.origin[start].page, text.origin[start].start), start, end)).take(2).collect()
        };
        let [whole, without_edges] = texts.map(look);
        // The first place of all is given, also when it runs over a page edge and a later one does not.
        let first = |places: &[((usize, usize), usize, usize)]| places.first().map(|p| p.0);
        let over_an_edge = match (first(&whole), first(&without_edges)) {
            (None, None) => return None,
            (Some(a), Some(b)) => b < a,
            (a, _) => a.is_none(),
        };
        let (at, start, end) = if over_an_edge { without_edges[0] } else { whole[0] };
        // The words around it come from the text with the marks.
        let (searched, text) = if over_an_edge { (texts[1], &self.without_edges) } else { (texts[0], &self.whole) };
        let start = text.origin.iter().position(|o| *o == searched.origin[start])?;
        let end = text.origin.iter().rposition(|o| *o == searched.origin[end - 1])? + 1;
        let spans = self.spans(text, start, end);
        Some(Place {
            several: whole.iter().chain(&without_edges).any(|place| place.0 != at),
            before: self.before(text, start),
            after: self.after(text, end),
            skipped: if over_an_edge { self.skipped(&spans) } else { vec![] },
            spans,
        })
    }

    /// Whether a tick mark stands before the quote in its line, or alone in the line before. Without
    /// the mark nobody knows whether that line of the contract holds at all.
    fn leaves_out_a_tick(&self, text: &Folded, start: usize) -> bool {
        let origin = text.origin[start];
        let page = self.pages[origin.page].text;
        let from = page[..origin.start].rfind('\n').map_or(0, |at| at + 1);
        let line = page[from..].split('\n').next().unwrap_or("");
        let at = origin.start - from;
        // The marks of a line, but for the bullet of a list.
        let marks_of = |line: &str| {
            let mut marks = self.marks.in_line(line);
            marks.retain(|(from, _)| self.marks.open || !line[..*from].trim().is_empty() || !line[*from..].starts_with(['●', '■']));
            marks
        };
        let marks = marks_of(line);
        if marks.iter().any(|(from, to)| (*from..*to).contains(&at)) {
            return marks_are_behind(line, &marks);
        }
        if marks_are_behind(line, &marks) {
            return false;
        }
        let rest = |line: &'a str| line.trim_start_matches(['\u{FE0E}', '\u{FE0F}']);
        let alone = |line: &'a str| marks_of(line).iter().any(|(from, to)| starts_an_item(&line[..*from]) && starts_an_item(rest(&line[*to..])));
        marks.iter().any(|(from, _)| *from < at) || self.line_before(origin.page, from).is_some_and(alone)
    }

    /// The line with text before a place, also on a page before. Running headers and footers are none.
    fn line_before(&self, page: usize, start: usize) -> Option<&'a str> {
        for at in (0..=page).rev() {
            let text = self.pages[at].text;
            let mut end = if at == page { start } else { text.len() };
            while end > 0 {
                let head = text[..end].strip_suffix('\n').unwrap_or(&text[..end]);
                let from = head.rfind('\n').map_or(0, |at| at + 1);
                let line = &head[from..];
                if !line.trim().is_empty() && !self.edges[at].iter().any(|edge| (edge.start..edge.end.max(edge.start + 1)).contains(&from)) {
                    return Some(line);
                }
                end = from;
            }
        }
        None
    }

    /// Whether the words after the quote say "☐ Yes ☒ No": then they decide about it.
    fn is_asked(&self, text: &Folded, end: usize) -> bool {
        let last = text.origin[end - 1];
        let next: String = self.pages[last.page].text[last.end..].chars().take(400).collect::<String>().to_lowercase();
        let parts: Vec<&str> = next.split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | ':' | '\u{2026}')).filter(|part| !part.is_empty()).collect();
        let near: String = parts.join(" ").chars().take(30).collect();
        let is_answer = |word: &&str| !matches!(*word, "" | "x" | "check" | "tick" | "choose" | "select" | "one");
        let words: Vec<&str> = near.split(|c: char| !c.is_alphanumeric()).filter(is_answer).collect();
        // Both, because many a sentence begins with "No".
        matches!(words.first(), Some(&("yes" | "no"))) && words.contains(&"yes") && words.contains(&"no") && (near.contains(TICKS) || !self.marks.brackets(&near).is_empty())
    }

    /// Whether the tick mark of the quote stands behind it: "The Tenant agrees ☐", "Yes ☐ No ☑".
    fn leaves_out_a_tick_behind(&self, text: &Folded, end: usize) -> bool {
        let last = text.origin[end - 1];
        let page = self.pages[last.page].text;
        let from = page[..last.start].rfind('\n').map_or(0, |at| at + 1);
        let line = page[from..].split('\n').next().unwrap_or("");
        let at = last.start - from;
        let marks = self.marks.in_line(line);
        if marks.iter().any(|(from, to)| (*from..*to).contains(&at)) {
            return !marks_are_behind(line, &marks);
        }
        marks_are_behind(line, &marks) && marks.iter().any(|(from, _)| *from > at)
    }

    /// The edge lines between the pages of a quote: what follows it on a page it leaves, and what
    /// comes before it on a page it enters.
    fn skipped(&self, spans: &[Span]) -> Vec<String> {
        let page = |s: &Span| self.pages.iter().position(|p| p.page == s.page).unwrap_or(0);
        let mut lines = Vec::new();
        for pair in spans.windows(2) {
            let (left, entered) = (page(&pair[0]), page(&pair[1]));
            for at in left..=entered {
                let within = |l: &&EdgeLine| (at > left || l.start >= pair[0].end) && (at < entered || l.end <= pair[1].start);
                lines.extend(self.edges[at].iter().filter(within).map(|l| self.pages[at].text[l.start..l.end].trim().to_string()));
            }
        }
        lines
    }

    fn spans(&self, text: &Folded, start: usize, end: usize) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        let mut last_page = None;
        for (c, o) in text.chars[start..end].iter().zip(&text.origin[start..end]) {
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
    fn original(&self, text: &Folded, at: usize) -> &str {
        let o = text.origin[at];
        &self.pages[o.page].text[o.start..o.end]
    }

    /// The words from one place to another as the contract writes them.
    fn words(&self, text: &Folded, start: usize, end: usize) -> Vec<String> {
        let mut out = String::new();
        for at in start..end {
            let c = text.chars[at];
            if matches!(c, ' ' | MAYBE_SPACE) {
                out.push(' ');
            } else if at == start || text.origin[at] != text.origin[at - 1] {
                out.push_str(self.original(text, at));
            }
            if c == LINE_HYPHEN {
                out.push(' ');
            }
        }
        out.split_whitespace().map(str::to_string).collect()
    }

    fn before(&self, text: &Folded, start: usize) -> Option<String> {
        let word_start = |at: usize| text.chars[..at.saturating_sub(1)].iter().rposition(|c| *c == ' ').map_or(0, |i| i + 1);
        let mut from = start;
        for _ in 0..WORDS_AROUND {
            from = word_start(from);
        }
        Some(self.words(text, from, start).join(" ")).filter(|w| !w.is_empty())
    }

    fn after(&self, text: &Folded, end: usize) -> Option<String> {
        let words = self.words(text, end, text.chars.len().min(end + 40 * WORDS_AROUND));
        Some(words[..words.len().min(WORDS_AROUND)].join(" ")).filter(|w| w.contains(char::is_alphanumeric))
    }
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

/// One way of writing for ligatures, quotation marks, dashes and spaces. Letters keep their case.
fn plain_type(c: char, out: &mut Vec<char>) {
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
        '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{FE0E}' | '\u{FE0F}' => {}
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
        c if c.is_whitespace() => out.push(' '),
        c => out.push(c),
    }
}

/// An accented small letter taken apart.
fn split_accent(c: char) -> Option<[char; 2]> {
    let find = |(accent, with, without): &(char, &str, &str)| Some([without.chars().nth(with.chars().position(|w| w == c)?)?, *accent]);
    if c.is_ascii() { None } else { ACCENTS.iter().find_map(find) }
}

fn fold_char(c: char, out: &mut Vec<char>) {
    if matches!(c, '•' | '‣' | '◦' | '▪') {
        return out.push(' ');
    }
    let from = out.len();
    plain_type(c, out);
    for c in out.split_off(from).into_iter().flat_map(char::to_lowercase) {
        match split_accent(c) {
            Some(parts) => out.extend(parts),
            None => out.push(c),
        }
    }
}

/// A word as it is written, apart from the shape of its quotation marks, dashes and ligatures.
pub fn as_written(word: &str) -> String {
    let mut plain = Vec::new();
    word.chars().for_each(|c| plain_type(c, &mut plain));
    let mut out = String::new();
    for c in plain.into_iter().filter(|c| *c != SOFT_HYPHEN) {
        let small = c.to_lowercase().next().unwrap_or(c);
        match split_accent(small) {
            Some([letter, accent]) => out.extend([if small == c { letter } else { letter.to_ascii_uppercase() }, accent]),
            None => out.push(c),
        }
    }
    out.trim().to_string()
}

/// A word without case, hyphens and bullets, to find where two texts run alongside each other.
pub fn loosely(word: &str) -> String {
    fold_pages(&[word], &[], Marks::default(), false).chars.into_iter().filter(|c| *c != '-').collect()
}

/// Fold the pages into one text. The lines in `skip`, given per page, count as white space, and so do
/// tick marks when it is `bare`.
fn fold_pages(pages: &[&str], skip: &[Vec<EdgeLine>], marks: Marks, bare: bool) -> Folded {
    fold(pages, skip, marks, bare, false)
}

fn fold(pages: &[&str], skip: &[Vec<EdgeLine>], marks: Marks, bare: bool, is_quote: bool) -> Folded {
    let mut raw: Vec<(char, Origin)> = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    for (page, text) in pages.iter().enumerate() {
        let skipped = skip.get(page).map_or(&[][..], |v| v.as_slice());
        let ticks = if bare { marks.all(text, is_quote) } else { vec![] };
        let mut next_tick = 0;
        for (start, c) in text.char_indices() {
            buf.clear();
            let gone = skipped.iter().any(|l| start >= l.start && start < l.end);
            while ticks.get(next_tick).is_some_and(|(_, to)| *to <= start) {
                next_tick += 1;
            }
            let tick = ticks.get(next_tick).is_some_and(|(from, _)| *from <= start);
            fold_char(if gone { '\n' } else if tick { ' ' } else { c }, &mut buf);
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
            SOFT_HYPHEN if letter(previous) && letter(raw.get(i + 1).map(|r| r.0)) => None,
            // Beside anything but letters it may be a hyphen or a minus that the font shows.
            SOFT_HYPHEN => Some('-'),
            '●' | '■' if !marks.open && raw[..i].iter().rev().find(|r| r.0 != ' ').is_none_or(|r| r.0 == '\n') => {
                LISTED.iter().find(|(_, plain)| *plain == c).map(|(listed, _)| *listed)
            }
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
fn fold_quote(quote: &str, marks: Marks, bare: bool) -> Vec<char> {
    let mut quote = quote.replace('…', "...");
    let mut from = 0;
    while let Some(at) = quote[from..].find("[Page ").map(|at| from + at) {
        let digits = quote[at + 6..].chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && quote[at + 6 + digits..].starts_with(']') {
            quote.replace_range(at..at + 7 + digits, "\n");
        }
        from = at + 1;
    }
    let folded = fold(&[&quote], &[], marks, bare, true).chars;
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
        let same = mark(a) == mark(b) || matches!((a, b), (LINE_HYPHEN, '-') | ('-', LINE_HYPHEN) | (MAYBE_SPACE, ' ') | (' ', MAYBE_SPACE));
        if same {
            i += 1;
            q += 1;
        } else if i > start && matches!(a, LINE_HYPHEN | MAYBE_SPACE) {
            i += 1;
        } else if i > start && mark(a) != a {
            i += if text.get(i + 1) == Some(&' ') { 2 } else { 1 };
        } else if matches!(b, LINE_HYPHEN | MAYBE_SPACE) {
            q += 1;
        } else {
            return None;
        }
    }
    (!cuts(text, start) && !cuts(text, i)).then_some(i)
}

/// Whether a cut before `at` parts "5 / 8" or a date, with or without spaces at the slash.
fn parts_at_a_slash(text: &[char], at: usize) -> bool {
    let no_gap = |c: &&char| !matches!(**c, ' ' | MAYBE_SPACE);
    let slash = |c: Option<&char>| matches!(c, Some('/' | '\u{2044}' | '\u{2215}'));
    let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
    let mut before = text[..at].iter().rev().filter(no_gap);
    let mut after = text[at..].iter().filter(no_gap);
    let (last, first) = (before.next(), after.next());
    (digit(last) && slash(first) && digit(after.next())) || (slash(last) && digit(first) && digit(before.next()))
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

    let slash = |c: char| matches!(c, '/' | '\u{2044}' | '\u{2215}');
    let percent = |c: char| matches!(c, '%' | '\u{2030}' | '\u{2031}' | '\u{FF05}' | '\u{066A}');
    // "1/2" or "½", which goes with the number before it: "5 1/2".
    let fraction = |i: usize| {
        let digits = text[i.min(text.len())..].iter().take_while(|c| digit(**c)).count();
        matches!(get(Some(i)), '\u{BC}'..='\u{BE}' | '\u{2150}'..='\u{215F}') || (digits > 0 && slash(get(Some(i + digits))) && digit(get(Some(i + digits + 1))))
    };

    let amount = |c: char| matches!(c, '$' | '€' | '£' | '¥');
    // "5", "5½" and "five (5)", when "percent" follows.
    let number = digit(a) || (a == ')' && digit(before)) || matches!(a, '\u{BC}'..='\u{BE}' | '\u{2150}'..='\u{215F}');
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
        || (a == '-' && (amount(b) || matches!(b, '₹' | '₪' | '₩') || matches!(next_word(at).as_str(), "eur" | "usd" | "us" | "gbp" | "chf" | "cad" | "aud")))
        || (number && percent(b))
        || (number && b == ' ' && percent(after))
        || (digit(a) && b == ' ' && (fraction(at + 1) || (text[at..].starts_with(&[' ', 'a', 'n', 'd', ' ']) && fraction(at + 5))))
        || (digit(before) && a == ' ' && fraction(at))
        || parts_at_a_slash(text, at)
        || ((word(a) || a == ')') && b == ' ' && (next_word(at + 1) == "percent" || (next_word(at + 1) == "per" && next_word((at + 5).min(text.len())) == "cent")))
        || (digit(a) && b == ',' && after == ' ' && group(at + 2))
        || (a == ' ' && before == ',' && digit(get(at.checked_sub(3))) && group(at))
        || (word(a) && b == ' ' && scale(at + 1))
        || (a == ' ' && word(before) && scale(at))
}

// ---- running headers, footers and page numbers ----

/// A line at the top or bottom of a page that is no part of the contract's sentences.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeLine {
    pub start: usize,
    pub end: usize,
    /// The line, with "#" for a number that counts the pages.
    pub shape: String,
    /// How far that number is ahead of the page's place in the contract, which starts at 0.
    pub ahead: Option<i64>,
}

/// The places an edge line can stand in: the first three lines of a page and the last three.
const TOP: [&str; 3] = ["top 1", "top 2", "top 3"];
const BOTTOM: [&str; 3] = ["bottom 1", "bottom 2", "bottom 3"];

/// The shapes of a line: as it is, and with "#" for each number in turn, together with how far that
/// number is ahead of the page. "of 9" behind it is a "#" too when there are nine pages.
fn shapes(line: &str, page: usize, pages: usize) -> Vec<(String, Option<i64>)> {
    let words: Vec<String> = line.replace('/', " / ").split_whitespace().map(str::to_string).collect();
    let mut out = vec![(line.split_whitespace().collect::<Vec<_>>().join(" "), None)];
    for (i, word) in words.iter().enumerate() {
        let core = word.trim_matches(|c: char| !c.is_alphanumeric());
        if core.is_empty() || core.len() > 4 || !core.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(number) = core.parse::<i64>() else { continue };
        let mut shape = words.clone();
        shape[i] = word.replace(core, "#");
        if let [between, total] = &mut shape[(i + 1).min(words.len())..(i + 3).min(words.len())] {
            if (between == "of" || between == "/") && *total == pages.to_string() {
                *total = "#".to_string();
            }
        }
        out.push((shape.join(" "), Some(number - page as i64)));
    }
    out
}

/// True for the shape of a line that is nothing but a page number: "#", "- # -", "Page # of 9".
pub fn is_page_number(shape: &str) -> bool {
    let rest = shape.to_lowercase().replace("page", " ").replace("of", " ");
    let first = shape.find(|c: char| c == '#' || c.is_ascii_digit());
    first.is_some_and(|at| shape[at..].starts_with('#')) && !rest.contains(char::is_alphabetic) && !rest.contains(['.', ',', '$', '€', '£', '%'])
}

/// "5.", "5.1" or "5.1.2", as a paragraph number is written.
fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.') && word.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// A line that opens a numbered paragraph ("5.2 Rent", "(a) The") or ends with a full stop is text
/// of the contract, however often it is repeated.
fn is_contract_text(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let (Some(first), Some(_)) = (words.next(), words.next()) else { return line.trim_end().ends_with('.') };
    is_number(first) || (first.len() <= 5 && first.ends_with(')')) || line.trim_end().ends_with('.')
}

/// The edge lines of every page, from the outer edge inwards and only as far as they follow each
/// other. There are two kinds, both at the same place of the page:
/// - a page number, one for each page, when the page before or after goes on counting in the same
///   shape. One that says "Page 3 of 9" on the third of nine pages needs no neighbour.
/// - a line of the same shape on at least 60 percent of all pages, or on 80 percent of the left or
///   of the right pages (at least three, or both pages of two). A line without a letter, such as
///   "$1,450.00" or "4711-22", is one only with `without_letters`.
pub fn edge_lines(pages: &[&str], without_letters: bool) -> Vec<Vec<EdgeLine>> {
    let lines: Vec<Vec<(usize, &str)>> = pages
        .iter()
        .map(|text| {
            let mut at = 0;
            let starts = text.split('\n').map(|l| {
                let start = at;
                at += l.len() + 1;
                (start, l)
            });
            starts.filter(|(_, l)| !l.trim().is_empty()).collect()
        })
        .collect();
    let places = |page: usize| {
        let lines = &lines[page];
        let top = lines.iter().zip(TOP).map(|(l, place)| (*l, place));
        top.chain(lines.iter().rev().zip(BOTTOM).map(|(l, place)| (*l, place))).collect::<Vec<_>>()
    };
    // The pages on which each shape stands at each place.
    type Key = (&'static str, String, Option<i64>);
    let mut seen: std::collections::HashMap<Key, std::collections::BTreeSet<usize>> = std::collections::HashMap::new();
    for page in 0..pages.len() {
        for ((_, line), place) in places(page) {
            for (shape, ahead) in shapes(line, page, pages.len()) {
                seen.entry((place, shape, ahead)).or_default().insert(page);
            }
        }
    }
    let runs = |on: &std::collections::BTreeSet<usize>, page: usize| {
        let side = |p: &usize| p % 2 == page % 2;
        let all = (pages.len() * 3).div_ceil(5).max(3);
        let one_side = ((0..pages.len()).filter(side).count() * 4).div_ceil(5).max(3);
        on.len() >= all || (pages.len() == 2 && on.len() == 2) || on.iter().filter(|p| side(p)).count() >= one_side
    };
    (0..pages.len())
        .map(|page| {
            let mut numbered = false;
            let mut kind = |line: &str, place: &'static str| -> Option<(String, Option<i64>)> {
                for (shape, ahead) in shapes(line, page, pages.len()).into_iter().rev() {
                    let on = &seen[&(place, shape.clone(), ahead)];
                    if is_page_number(&shape) {
                        let counts_on = on.contains(&(page + 1)) || (page > 0 && on.contains(&(page - 1)));
                        let says_so = ahead == Some(1) && shape.to_lowercase().starts_with("page # of #");
                        if !numbered && (counts_on || says_so) {
                            numbered = true;
                            return Some((shape, ahead));
                        }
                    } else if !is_contract_text(line) && (without_letters || line.contains(char::is_alphabetic)) && runs(on, page) {
                        return Some((shape, ahead));
                    }
                }
                None
            };
            let mut found: Vec<EdgeLine> = Vec::new();
            for places in places(page).chunk_by(|a, b| a.1.as_bytes()[0] == b.1.as_bytes()[0]) {
                for ((start, line), place) in places {
                    if found.iter().any(|l| l.start == *start) {
                        break;
                    }
                    let Some((shape, ahead)) = kind(line, place) else { break };
                    found.push(EdgeLine { start: *start, end: start + line.len(), shape, ahead });
                }
            }
            found.sort_by_key(|l| l.start);
            found
        })
        .collect()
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

    fn other_mark(pages: &[&str], quote: &str) -> Option<Place> {
        let list = pages.iter().zip(1..).map(|(text, page)| PageText { page, text }).collect();
        match Contract::new(list).find(quote) {
            Lookup::OtherMark(place) => Some(place),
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
            ("The late fee is 5 % of the rent.", vec!["The late fee is 5"]),
            ("The late fee is 5\n% of the rent.", vec!["The late fee is 5"]),
            ("The late fee is 5 1/2 percent of rent.", vec!["The late fee is 5", "1/2 percent of rent"]),
            ("Rent is 5 \u{2030} of it.", vec!["Rent is 5"]),
            ("The rent is 5\u{2030} of it.", vec!["The rent is 5"]),
            ("The rent is 5\u{2044}8 of it.", vec!["The rent is 5", "8 of it."]),
            ("The rent changes by \u{AD}5 percent.", vec!["The rent changes by 5 percent"]),
            ("The late fee is 5 \u{BD} percent.", vec!["The late fee is 5"]),
            ("A term of 12\u{AD}18 months.", vec!["A term of 1218 months"]),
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

    /// Who pays, who may enter: a mark says it, so another mark is another contract.
    #[test]
    fn a_tick_mark_counts_and_the_bullet_of_a_list_may_be_left_out() {
        let ticked = "Repairs are paid by: \u{25CB} Landlord \u{25CF} Tenant";
        let lines = "Repairs are paid by:\n\u{25CB} Landlord\n\u{25CF} Tenant";
        for text in [ticked, lines] {
            assert_eq!(found(&[text], text).len(), 1);
            for fake in ["paid by: \u{25CF} Landlord \u{25CB} Tenant", "Repairs are paid by: Landlord", "Repairs are paid by: \u{25CF} Landlord"] {
                assert_eq!(found(&[text], fake), vec![], "{fake}");
            }
        }
        for (open, chosen) in [('\u{25CB}', '\u{25CF}'), ('\u{2610}', '\u{2612}'), ('\u{25A1}', '\u{25A0}')] {
            for gap in [" ", "\n"] {
                let text = format!("Repairs:{gap}{open} The Landlord pays for all repairs{gap}{chosen} The Tenant pays for all repairs");
                for quote in ["The Landlord pays for all repairs", "Landlord pays for all repairs", "The Tenant pays for all repairs"] {
                    assert_eq!(found(&[&text], quote), vec![], "{quote:?} in {text:?}");
                    assert_eq!(found(&[&text.replace(open, "[ ]").replace(chosen, "[x]")], quote), vec![], "{quote:?}, typed marks");
                }
                assert_eq!(found(&[&text], &format!("{chosen} The Tenant pays for all repairs")).len(), 1, "{text:?}");
            }
        }
        let own_line = "Repairs:\n\u{25CB}\nThe Landlord pays for all repairs\n\u{25CF}\nThe Tenant pays for all repairs";
        assert_eq!(found(&[own_line], "The Landlord pays for all repairs"), vec![]);
        for (open, chosen) in [("( )", "(x)"), ("[  ]", "[X]"), ("\u{F0A8}", "\u{F0FE}")] {
            let text = format!("Repairs:\n{open} The Landlord pays for all repairs\n{chosen} The Tenant pays for all repairs");
            assert!(other_mark(&[&text], "The Landlord pays for all repairs").is_some(), "{open}");
            assert_eq!(found(&[&text], &format!("{chosen} The Tenant pays for all repairs")).len(), 1, "{chosen}");
        }
        // Marks behind their words.
        for mark in ["\u{2610}", "\u{2611}", "\u{2713}"] {
            let text = format!("Pets are allowed.\nThe Tenant agrees to pay for them {mark}\nThe Tenant keeps the garden.");
            assert!(other_mark(&[&text], "The Tenant agrees to pay for them").is_some(), "{mark}");
            for quote in [format!("The Tenant agrees to pay for them {mark}"), "The Tenant keeps the garden.".into(), "Pets are allowed.".into()] {
                assert_eq!(found(&[&text], &quote).len(), 1, "{quote}");
            }
        }
        let both = "Pets are allowed \u{2610} Pets are forbidden \u{2611}";
        assert!(other_mark(&[both], "Pets are allowed").is_some());
        assert!(other_mark(&[both], "Pets are forbidden").is_some());
        for own in ["Pets are allowed \u{2610}", "Pets are forbidden \u{2611}", both] {
            assert_eq!(found(&[both], own).len(), 1, "{own}");
        }
        // A mark on a line of its own is that of the whole next line.
        for quote in ["Option A: The Landlord pays for repairs", "The Landlord pays for repairs"] {
            assert!(other_mark(&["\u{2610}\nOption A: The Landlord pays for repairs"], quote).is_some(), "{quote}");
        }
        // Marks alone are no words.
        for marks in ["[x] [x] [x]", "(x) (x) (x) rent", "\u{2610} \u{2611} \u{2612}"] {
            for text in ["The Tenant pays the rent on time.", "[x] The Tenant pays the rent on time."] {
                assert!(found(&[text], marks).is_empty() && other_mark(&[text], marks).is_none(), "{marks}");
            }
        }
        // The tenth point of a list is no mark.
        assert_eq!(found(&["(ix) The Tenant pays.\n(x) The Landlord repairs the roof."], "The Landlord repairs the roof").len(), 1);
        assert_eq!(found(&["the greater of (x) five percent of the rent and (y) ten dollars"], "five percent of the rent").len(), 1);
        for open in ["()", "(_)", "[_]", "( _ )"] {
            for text in [format!("{open} The Landlord pays for all repairs"), format!("Repairs: {open} The Landlord pays for all repairs (x) The Tenant does")] {
                assert!(other_mark(&[&text], "The Landlord pays for all repairs").is_some(), "{text}");
            }
        }
        // Blanks of a draft are no marks.
        for text in [
            "The rent is $[\u{25CF}]. The Tenant pays it on the first day.",
            "The rent is [\u{25CF}] dollars. The Tenant pays it on the first day.",
            "Within [ ] days The Tenant pays it on the first day.",
            "For $[ ] and $[___] The Tenant pays it on the first day.",
            "By form() and form() The Tenant pays it on the first day.",
        ] {
            assert_eq!(found(&[text], "The Tenant pays it on the first day").len(), 1, "{text}");
        }
        assert_eq!(found(&["It ends within [ ] days of notice."], "It ends within [ ] days of notice.").len(), 1);
        // A filled mark beside open ones is no bullet.
        assert_eq!(found(&["It says:\n\u{25CB} one\n\u{25CF} pay the rent\n\u{25CF} keep the peace"], "pay the rent keep the peace"), vec![]);
        assert_eq!(place(&[ticked], "Repairs are paid by:").unwrap().after.unwrap(), ": \u{25CB} Landlord \u{25CF} Tenant");
        for bullet in ['\u{25CF}', '\u{25A0}', '\u{2022}'] {
            let list = format!("The Tenant shall:\n{bullet} pay the rent\n{bullet} keep the peace");
            for quote in ["The Tenant shall: pay the rent keep the peace".to_string(), list.clone()] {
                assert_eq!(found(&[&list], &quote).len(), 1, "{bullet} {quote}");
            }
            assert_eq!(found(&[&list], "keep the peace").len(), 1, "one line of a list, {bullet}");
        }
    }

    /// Words that stand there are never called missing, whatever the marks around them mean.
    #[test]
    fn words_beside_another_mark_are_told_from_words_that_are_missing() {
        let nested = "The Tenant shall:\n\u{25CF} pay the rent on time\n\u{25CB} by bank transfer only\n\u{25CB} without any deduction\n\u{25CF} keep the peace at night";
        let agreed = "The Tenant shall:\n\u{25CF} pay the rent on time\n\u{25CF} keep the peace at night\nI agree [ ]";
        for (text, quote) in [
            (nested, "by bank transfer only"),
            (nested, "pay the rent on time by bank transfer only without any deduction"),
            (nested, "The Tenant shall: pay the rent on time"),
            (nested, "keep the peace at night"),
            // The option that was chosen, without its mark, and a mark that only the quote has.
            ("Repairs:\n\u{2610} The Landlord pays for them\n\u{2612} The Tenant pays for them", "The Tenant pays for them"),
            ("Repairs: [ ] The Landlord pays for them [x] The Tenant pays for them", "Repairs: [x] The Landlord pays for them"),
            ("The Tenant pays the rent on time.", "\u{25CF} The Tenant pays the rent on time."),
            ("Paid by: \u{25CB} the Landlord \u{25CF} the Tenant", "\u{25CF} the Landlord \u{25CB} the Tenant"),
        ] {
            assert!(other_mark(&[text], quote).is_some(), "{quote}");
            assert_eq!(found(&[text], quote), vec![], "{quote}");
        }
        let place = other_mark(&["Page one.", nested], "by bank transfer only").unwrap();
        assert_eq!((place.spans[0].page, place.before.unwrap().ends_with("on time \u{25CB}"), place.after.as_deref()), (2, true, Some("\u{25CB} without any deduction \u{25CF} keep the peace at night")));
        assert_eq!(found(&[nested], nested).len(), 1, "with its marks it is found");
        // A box behind a text does not make the bullets of a list into marks.
        for quote in ["pay the rent on time", "The Tenant shall: pay the rent on time keep the peace at night"] {
            assert_eq!(found(&[agreed], quote).len(), 1, "{quote}");
        }
        for missing in ["pay the rent in gold", "by bank transfer never", "keep the peace at noon"] {
            assert!(other_mark(&[nested], missing).is_none() && found(&[nested], missing).is_empty(), "{missing}");
        }
    }

    #[test]
    fn the_place_given_is_the_first_one_also_when_it_runs_over_a_page_edge() {
        let page = |n: usize, body: &str| format!("Example Lease Agreement\n{body}\n{n}");
        let texts = [page(1, "The Tenant shall return"), page(2, "all the keys."), page(3, "The Tenant shall return all the keys.")];
        let pages: Vec<&str> = texts.iter().map(String::as_str).collect();
        let place = place(&pages, "The Tenant shall return all the keys.").unwrap();
        assert_eq!((place.spans.iter().map(|s| s.page).collect::<Vec<_>>(), place.several), (vec![1, 2], true));
        assert_eq!(place.skipped, ["1", "Example Lease Agreement"]);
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

    /// A quote can leave out a "not" or an exception, so the words around it are always given.
    #[test]
    fn the_words_just_before_and_after_a_quote_are_given() {
        for (text, quote, before, after) in [
            ("The Tenant shall not pay the taxes on land.", "pay the taxes on land.", "The Tenant shall not", ""),
            ("The Tenant shall not, under Sec. 4.2, pay the taxes on land.", "pay the taxes on land", "The Tenant shall not, under Sec. 4.2,", ""),
            ("The Tenant shall not, under Sec.\n4.2 Pay the taxes on land.", "Pay the taxes on land", "The Tenant shall not, under Sec. 4.2", ""),
            ("The Tenant shall not:\n(a) smoke indoors;\n(b) sublet the whole flat.\n(c) Keep pets.", "sublet the whole flat", "The Tenant shall not: (a) smoke indoors; (b)", ". (c) Keep pets."),
            ("The Tenant may sublet, subject to Sec. 4.2 and only with consent.", "The Tenant may sublet", "", ", subject to Sec. 4.2 and only with consent."),
            ("5. RENT\n5.1 The Tenant shall pay rent.\n5.2 The rent is due monthly.", "The Tenant shall pay rent.", "5. RENT 5.1", ". 5.2 The rent is due monthly."),
            ("5.1 The Tenant shall pay every month.\n5.2 The rent is due early.\n5.3 No pets are allowed.", "The rent is due early.", "5.1 The Tenant shall pay every month. 5.2", ". 5.3 No pets are allowed."),
            // A line may end like a sentence, and the word that turns the meaning still stands beside it.
            ("The Tenant shall not do any of these:\n1. Keep animals in the premises.\n2. Sublet the whole flat.", "Sublet the whole flat.", "not do any of these: 1. Keep animals in the premises. 2.", ""),
            ("These acts are strictly forbidden.\n1. Keep pets in the premises.", "Keep pets in the premises.", "These acts are strictly forbidden. 1.", ""),
            ("The Tenant may end this lease at any moment.\nProvided that the Landlord has agreed.", "The Tenant may end this lease at any moment.", "", ". Provided that the Landlord has agreed."),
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

    #[test]
    fn a_quote_runs_over_a_page_edge_and_names_what_it_skips() {
        let page = |n: usize, body: &str| format!("Example Lease Agreement\nVersion of June 2\n{body}\nInitials\n{n}");
        let texts = [
            page(1, "Section 1. The Tenant shall return the keys and all ac-"),
            page(2, "cess cards within\n30"),
            page(3, "days after the end of the term."),
            page(4, "Section 4. Other text."),
        ];
        let pages: Vec<&str> = texts.iter().map(String::as_str).collect();
        let quote = "The Tenant shall return the keys and all access cards within 30 days after the end of the term.";
        let want = vec![(1, "The Tenant shall return the keys and all ac-"), (2, "cess cards within\n30"), (3, "days after the end of the term")];
        assert_eq!(found(&pages, quote), want);
        let skipped = place(&pages, quote).unwrap().skipped;
        assert_eq!(skipped, ["Initials", "1", "Example Lease Agreement", "Version of June 2", "Initials", "2", "Example Lease Agreement", "Version of June 2"]);
        assert_eq!(found(&pages, "access cards within days after the end"), vec![], "the 30 is not a page number");
        assert!(place(&pages, "Example Lease Agreement Version of June 2").unwrap().skipped.is_empty(), "a running line can be quoted too");
        // Even a word of the contract that looks like a running line is never skipped without a word.
        let two = ["The Tenant shall\nnot", "smoke indoors and shall\nnot"];
        assert_eq!(place(&two, "The Tenant shall smoke indoors").unwrap().skipped, ["not"]);
    }

    #[test]
    fn edge_lines_are_told_from_the_text() {
        let shapes = |pages: &[&str], without_letters| edge_lines(pages, without_letters).into_iter().map(|p| p.into_iter().map(|l| l.shape).collect::<Vec<_>>().join("|")).collect::<Vec<_>>();
        for (pages, want) in [
            (vec!["One.\n- 1 -", "Two.\n- 2 -"], vec!["- # -", "- # -"]),
            (vec!["One.\nPage 1 of 1"], vec!["Page # of #"]),
            (vec!["One.\n1/3", "Two.\n2/3", "Three.\n3/3"], vec!["# / #"; 3]),
            (vec!["One.\n9998", "Two.\n9999", "Three.\n10000"], vec!["#", "#", ""]),
            (vec!["Lease\nOne.", "Lease\nTwo."], vec!["Lease", "Lease"]),
            (vec!["Left\nA.", "Right\nB.", "Left\nC.", "Right\nD.", "Left\nE.", "Right\nF."], vec!["Left", "Right", "Left", "Right", "Left", "Right"]),
            (vec!["Lease, page 7\nA.", "Lease, page 8\nB.", "Lease, page 9\nC."], vec!["Lease, page #"; 3]),
            // Numbers and lines that belong to the contract.
            (vec!["a share of\n1/2", "of all costs."], vec!["", ""]),
            (vec!["a share of\n5/12", "of all costs and\n7/12", "of the rest."], vec!["", "", ""]),
            (vec!["two votes, that is\n2 of 3", "arbitrators."], vec!["", ""]),
            (vec!["Notice of\n30", "days is due."], vec!["", ""]),
            (vec!["Notice of\nPage 3 of 9", "B."], vec!["", ""]),
            (vec!["ends in\n12/2031", "B.\n12/2032", "C."], vec!["", "", ""]),
            (vec!["$1,450.00\nA.", "$1,450.00\nB.", "$9,450.00\nC."], vec!["", "", ""]),
            (vec!["Rent 900\nyear one", "Rent 900\nyear two", "Rent 950\nyear three"], vec!["", "", ""]),
            (vec!["Parking included\na", "b", "Parking included\nc", "d", "Parking included\ne", "f", "g"], vec![""; 7]),
            (vec!["1.1 The Tenant pays\na b", "1.1 The Tenant pays\nc d", "1.1 The Tenant pays\ne f"], vec!["", "", ""]),
            (vec!["stays tidy.\na b", "stays tidy.\nc d"], vec!["", ""]),
        ] {
            for without_letters in [false, true] {
                assert_eq!(shapes(&pages, without_letters), want, "{pages:?}");
            }
        }
        // Repeated lines without a letter: text for a quote, left out and named in a comparison.
        for line in ["12/2031", "$1,450.00", "30", "1/2", "4711-22"] {
            let pages = ["A.", "B.", "C."].map(|text| format!("{text}\n{line}"));
            let pages = pages.each_ref().map(String::as_str);
            assert_eq!((shapes(&pages, false), shapes(&pages, true)), (vec![String::new(); 3], vec![line.to_string(); 3]));
            let texts = [format!("The rent for the flat is\n{line}"), format!("each month and the deposit is\n{line}")];
            let contract = Contract::new(texts.iter().zip(1..).map(|(text, page)| PageText { page, text }).collect());
            assert_eq!(contract.find("The rent for the flat is each month"), Lookup::Missing, "{line}");
        }
    }

    /// A mark belongs to the words of its own line, in front or behind as that line writes it.
    #[test]
    fn a_quote_does_not_borrow_the_mark_of_the_next_or_the_line_before() {
        let next = "The landlord pays for repairs\n\u{2610} Pets are allowed";
        assert!(other_mark(&[next], "The landlord pays for repairs \u{2610}").is_some());
        assert_eq!(found(&[next], "The landlord pays for repairs \u{2610}"), vec![]);
        assert_eq!(found(&[next], "The landlord pays for repairs").len(), 1);
        assert_eq!(found(&[next], "\u{2610} Pets are allowed").len(), 1);
        let before = "Pets are allowed \u{2610}\nThe landlord pays for repairs";
        assert!(other_mark(&[before], "\u{2610} The landlord pays for repairs").is_some());
        assert_eq!(found(&[before], "\u{2610} The landlord pays for repairs"), vec![]);
        assert_eq!(found(&[before], "The landlord pays for repairs").len(), 1);
        assert_eq!(found(&[before], "Pets are allowed \u{2610}").len(), 1);
    }

    /// U+FE0F and U+FE0E sit on the mark, so they count with it and vanish with it.
    #[test]
    fn a_presentation_selector_is_part_of_the_tick_mark() {
        for selector in ['\u{FE0F}', '\u{FE0E}'] {
            let text = format!("The tenant accepts the fee \u{2611}{selector}");
            assert!(other_mark(&[&text], "The tenant accepts the fee").is_some(), "{selector:?}");
            assert_eq!(found(&[&text], "The tenant accepts the fee"), vec![], "{selector:?}");
            for quote in ["The tenant accepts the fee \u{2611}".to_string(), format!("The tenant accepts the fee \u{2611}{selector}")] {
                assert_eq!(found(&[&text], &quote).len(), 1, "{quote}");
            }
            let plain = "The tenant accepts the fee \u{2611}";
            assert_eq!(found(&[plain], &format!("The tenant accepts the fee \u{2611}{selector}")).len(), 1, "{selector:?}");
        }
    }

    /// A digit, a slash and a digit with a gap beside the slash is one number.
    #[test]
    fn a_quote_never_cuts_a_spaced_fraction_or_date() {
        for slash in ["/", "\u{2044}", "\u{2215}"] {
            for (left, right) in [(" ", " "), ("", " "), (" ", ""), ("\n", "\n"), ("", "\n")] {
                let text = format!("The late fee is 5{left}{slash}{right}8 of the rent");
                for fake in ["The late fee is 5", "8 of the rent"] {
                    assert_eq!(found(&[&text], fake), vec![], "{fake:?} from {text:?}");
                }
                assert_eq!(found(&[&text], &text).len(), 1, "{text}");
                assert_eq!(found(&[&text], &format!("The late fee is 5{left}{slash}{right}8")).len(), 1, "{text}");
                assert_eq!(found(&[&text], &format!("5{left}{slash}{right}8 of the rent")).len(), 1, "{text}");
                assert_eq!(found(&[&text], &format!("is 5{left}{slash}{right}8 of")).len(), 1, "{text}");
            }
        }
        for part in ["it is due on 1", "it is due on 1 / 2", "2 / 2027 unless paid", "2027 unless paid today"] {
            assert_eq!(found(&["it is due on 1 / 2 / 2027 unless paid today"], part), vec![], "{part}");
        }
        for (text, quote) in [
            ("pay rent and/or fees now", "pay rent and/or fees now"),
            ("pay rent and/or fees now", "pay rent and/or"),
            ("due on 1 / 2 / 2027 unless paid", "due on 1 / 2 / 2027 unless paid"),
            ("Unit 5 / Tenant shall pay rent", "Unit 5 / Tenant shall pay"),
            ("See Unit 5 / Tenant tomorrow please", "See Unit 5"),
        ] {
            assert_eq!(found(&[text], quote).len(), 1, "{quote} from {text}");
        }
    }

    /// Only an empty bracket may say that a filled circle is a tick and not a list bullet.
    #[test]
    fn only_an_empty_bracket_makes_the_bullet_of_a_list_into_a_mark() {
        for filled in ["[x] I agree to this lease", "(x) I agree to this lease"] {
            let text = format!("\u{25CF} Pay the rent on time\n{filled}");
            assert_eq!(found(&[&text], "Pay the rent on time").len(), 1, "{text}");
        }
        for empty in ["[ ] I agree to this lease", "( ) I agree to this lease", "[_] I agree to this lease"] {
            let text = format!("\u{25CF} Pay the rent on time\n{empty}");
            assert_eq!(found(&[&text], "Pay the rent on time"), vec![], "{text}");
            assert!(other_mark(&[&text], "Pay the rent on time").is_some(), "{text}");
        }
    }

    #[test]
    fn no_bracket_makes_the_check_fail() {
        let open = "The Landlord (\"Owner\" and\nthe Tenant) agree to this [draft\nlease].";
        assert_eq!(found(&[open], "and the Tenant) agree to this").len(), 1);
        for odd in ["(", "[", "[x", "(x", "[ ", "The Tenant pays the rent (the", "\u{2610}\u{FE0F}", "[\u{FE0F}", "[]()[x](x)"] {
            for text in [odd, open, "", "\n", "[\n]"] {
                let _ = (place(&[text, odd], &format!("{odd} the Tenant agree {odd}")), place(&[text], odd));
            }
        }
    }

    const REPAIRS: &str = "The Landlord pays for all repairs";

    #[test]
    fn a_mark_is_seen_wherever_an_item_starts_and_ends() {
        for text in [
            "1. [ ] The Landlord pays for all repairs", "a) [ ] The Landlord pays for all repairs", "(iv) [x] The Landlord pays for all repairs",
            "3.1 [ ] The Landlord pays for all repairs", "- [ ] The Landlord pays for all repairs", "\u{2022} [ ] The Landlord pays for all repairs",
            "Repairs: [ ] The Landlord pays for all repairs", "[\u{A0}] The Landlord pays for all repairs", "[\t] The Landlord pays for all repairs",
            "The Landlord pays for all repairs \u{2610};", "The Landlord pays for all repairs \u{2610} ____", "The Landlord pays for all repairs (\u{2610})",
            "The Landlord pays for all repairs\t\u{2610}\t", "The Landlord pays for all repairs \u{2610} Initials: ____", "The Landlord pays for all repairs \u{2610} Date: 5/1",
            "The Landlord pays for all repairs ........................ \u{2610} Yes \u{2612} No", "The Landlord pays for all repairs (check one): [ ] Yes      ______ [x] No",
            "1. \u{2610}\nThe Landlord pays for all repairs", "\u{2610} (a)\nThe Landlord pays for all repairs",
            "The Landlord pays for all repairs: \u{2610} Yes \u{2612} No", "The Landlord pays for all repairs\n[ ] Yes [x] No", "The Landlord pays for all repairs? Yes \u{2610} No \u{2612}",
        ] {
            assert!(other_mark(&[text], REPAIRS).is_some(), "{text}");
        }
        for mark in "\u{2716}\u{2715}\u{2752}\u{2B1C}\u{2705}\u{26AA}\u{26AB}\u{1F532}\u{274C}\u{25A2}\u{F0FB}\u{F06F}\u{F071}".chars() {
            assert!(other_mark(&[&format!("{mark} {REPAIRS}")], REPAIRS).is_some(), "{mark}");
        }
        for text in ["1. The Landlord pays for all repairs", "The rent (x) and\nThe Landlord pays for all repairs", "The Landlord pays for all repairs. No pets are allowed.",
                     "Ask Mr. [ ] and\nThe Landlord pays for all repairs"] {
            assert_eq!(found(&[text], REPAIRS).len(), 1, "{text}");
        }
        for (text, quote) in [
            ("\u{25CF} pay the rent on time\n\u{25CF} No pets are allowed here", "pay the rent on time"),
            ("\u{2610} Smoking is allowed outside\n\u{2610} No pets are allowed", "\u{2610} Smoking is allowed outside"),
            ("The Tenant pays the rent on time.\n[x] No pets are allowed", "The Tenant pays the rent on time."),
            ("- a late fee of $50\n- 30 days notice before any change", "a late fee of $50"),
            ("- a late fee of $50\n- 30 days notice before any change", "30 days notice before any change"),
            ("The lease ends in 2031 \u{2014} 30 days notice is needed", "The lease ends in 2031"),
            ("I agree to pay for repairs \u{2612} Initials: ab", "I agree to pay for repairs \u{2612}"),
            ("Rent starts on: \u{2612} Date of signing \u{2610} The first day", "\u{2612} Date of signing"),
            ("Attached: \u{2612} Other guests may stay \u{2610} Named guests", "\u{2612} Other guests may stay"),
        ] {
            assert_eq!(found(&[text], quote).len(), 1, "{quote:?} of {text:?}");
        }
        assert!(other_mark(&["\u{2610}\u{FE0F}\nThe Landlord pays for all repairs"], REPAIRS).is_some());
        for (text, quote) in [
            ("\u{2610} The Landlord pays for all repairs \u{2612} The Tenant pays for all repairs", "\u{2610} The Landlord pays for all repairs \u{2612}"),
            ("The Landlord pays for all repairs. \u{2610} Pets are allowed in the garden.", "The Landlord pays for all repairs. \u{2610}"),
            ("Fee: [ ] $500 a month [x] $900 a month", "$500 a month"),
            ("Rent starts on: \u{2612} Date of signing \u{2610} The first day: a Monday", "The first day: a Monday"),
            ("Attached: [x] Named guests may stay [ ] Other guests may stay", "Other guests may stay"),
        ] {
            assert!(other_mark(&[text], quote).is_some(), "{quote:?} of {text:?}");
        }
        assert!(other_mark(&["Repairs are paid as marked.\n\u{2610}", " ", "The Landlord pays for all repairs"], REPAIRS).is_some());
        let pages = ["Repairs are paid as marked here.\n\u{2610}\nLease 1", "The Landlord pays for all repairs\nLease 2", "Pets are allowed in the garden.\nLease 3"];
        assert!(other_mark(&pages, REPAIRS).is_some());
        assert_eq!(found(&pages, "Pets are allowed in the garden").len(), 1);
    }

    #[test]
    fn what_looks_like_a_mark_and_is_none() {
        let blank = "This lease is made on\n[____] between the Landlord and the Tenant\n\u{25CF} Pay the rent on time";
        for quote in ["between the Landlord and the Tenant", "Pay the rent on time"] {
            assert_eq!(found(&[blank], quote).len(), 1, "{quote}");
        }
        // Points of a list that go on to (y). With an empty round bracket beside it "(x)" is one.
        assert_eq!(found(&["(x) The Landlord pays for all repairs\n(y) The Tenant pays the rent"], REPAIRS).len(), 1);
        assert!(other_mark(&["(x) The Landlord pays for all repairs\n( ) The Tenant pays for (y) all repairs"], REPAIRS).is_some());
        assert_eq!(found(&["It ends after [ ] 12 or [ ] 24 months of quiet living"], "24 months of quiet living").len(), 1);
        let front = "\u{2610} The Landlord pays \u{2610} The Tenant pays everything else \u{2610}";
        assert!(other_mark(&[front], "The Tenant pays everything else").is_some());
        assert_eq!(found(&[front], "\u{2610} The Tenant pays everything else").len(), 1);
    }

    #[test]
    fn a_number_keeps_what_belongs_to_it() {
        for (text, part) in [
            ("The deposit is -$500 a month in winter", "$500 a month in winter"), ("The deposit is -EUR 500 a month", "EUR 500 a month"),
            ("The late fee is five percent of it", "The late fee is five"), ("The late fee is 5 (five) percent of it", "The late fee is 5 (five)"), ("A term of 12-18 months in all", "A term of 12"),
            ("The late fee is five (5) percent of it", "The late fee is five (5)"), ("The late fee is five (5)% of it", "The late fee is five (5)"),
            ("The late fee is 5 and 1/2 percent of it", "The late fee is 5"), ("The late fee is 5\u{BD} % of it", "The late fee is 5\u{BD}"), ("The late fee is 5\u{BD} percent of it", "The late fee is 5\u{BD}"),
        ] {
            assert_eq!(found(&[text], part), vec![], "{part:?} of {text:?}");
            assert_eq!(found(&[text], text).len(), 1, "{text}");
        }
        for (text, part) in [("The Tenant pays 5 and the Landlord pays 6 of them", "The Tenant pays 5"), ("See section (5) for the rest of it", "See section (5)")] {
            assert_eq!(found(&[text], part).len(), 1, "{part:?} of {text:?}");
        }
    }

    #[test]
    fn a_long_form_on_one_page_is_checked_quickly() {
        let form = "\u{2610} The Tenant shall keep the garden and the path to the house in good order at all times of the year\n".repeat(6000);
        let begin = std::time::Instant::now();
        assert!(other_mark(&[&form], "The Tenant shall keep the garden").is_some());
        assert!(begin.elapsed().as_secs() < 20, "{:?}", begin.elapsed());
    }
}
