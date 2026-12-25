//! The fifty-edit test case: a synthetic lease and a copy with fifty planted edits.
//! Every sentence is made up. No dependencies, so it can be used from plain tests.

const FILL: &[&str] = &[
    "subject to the building rules",
    "unless an emergency requires otherwise",
    "except on public holidays",
    "and shall wear a visible badge",
    "using the service corridor only",
    "after signing the visitor log",
    "with the cost shared equally",
    "at the Landlord's own expense",
    "and the Tenant may be present",
    "during normal business hours",
    "and shall leave the unit tidy",
];

pub const STORAGE: &[&str] = &["north", "south", "east", "west", "upper", "lower", "back", "side"];

#[derive(Debug, Clone)]
pub struct PlantedEdit {
    pub index: usize,
    /// "number", "modal", "not", "days", "delete", "insert"
    pub kind: &'static str,
    /// The paragraph heading ("7.3") the edit sits in.
    pub heading: String,
    /// Words that must show up on the old side of a change (deleted words), if any.
    pub old_words: Option<String>,
    /// Words that must show up on the new side of a change, if any.
    pub new_words: Option<String>,
}

pub struct FiftyEdits {
    pub paragraphs_a: Vec<String>,
    pub paragraphs_b: Vec<String>,
    pub edits: Vec<PlantedEdit>,
}

fn paragraph(i: usize) -> (String, String, usize, usize) {
    let heading = format!("{}.{}", 1 + i / 10, 1 + i % 10);
    let amount = 1000 + i * 37;
    let days = 10 + i % 20;
    let stem = ["The Tenant", "Each Tenant", "The Lessee", "The Tenant named above"][i % 4];
    let text = format!(
        "{heading} {stem} shall pay {amount} dollars to the Landlord within {days} days of the {}th day of the month, and the Landlord may enter on {} hours notice to inspect unit {} and the {} storage room, {}.",
        1 + i % 28,
        24 + i,
        100 + i,
        STORAGE[i % STORAGE.len()],
        FILL[(i * 5 + i / 3) % FILL.len()]
    );
    (heading, text, amount, days)
}

/// 60 paragraphs; fifty of them get one edit each, in order, and ten stay as they were.
pub fn fifty() -> FiftyEdits {
    let mut a = Vec::new();
    let mut b = Vec::new();
    let mut edits = Vec::new();
    for i in 0..60 {
        let (heading, text, amount, days) = paragraph(i);
        a.push(text.clone());
        if i >= 50 {
            b.push(text);
            continue;
        }
        let storage = STORAGE[i % STORAGE.len()];
        let (new_text, kind, old_words, new_words) = match i % 6 {
            0 => (
                text.replace(&format!("{amount} dollars"), &format!("{} dollars", amount + 13)),
                "number",
                Some(amount.to_string()),
                Some((amount + 13).to_string()),
            ),
            1 => (text.replace("shall pay", "may pay"), "modal", Some("shall".to_string()), Some("may".to_string())),
            2 => (text.replace("may enter", "may not enter"), "not", None, Some("not".to_string())),
            3 => (
                text.replace(&format!("within {days} days"), &format!("within {} days", days + 7)),
                "days",
                Some(days.to_string()),
                Some((days + 7).to_string()),
            ),
            4 => (
                text.replace(&format!(" and the {storage} storage room"), ""),
                "delete",
                Some(format!("{storage} storage room")),
                None,
            ),
            _ => (
                text.replace("the Landlord may enter", "the Landlord or its agent may enter"),
                "insert",
                None,
                Some("or its agent".to_string()),
            ),
        };
        assert_ne!(new_text, text, "edit {i} changed nothing");
        b.push(new_text);
        edits.push(PlantedEdit { index: i, kind, heading, old_words, new_words });
    }
    FiftyEdits { paragraphs_a: a, paragraphs_b: b, edits }
}

/// Wrap paragraphs into lines of at most `width` characters.
pub fn wrap_paragraphs(paragraphs: &[String], width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for p in paragraphs {
        let mut cur = String::new();
        for w in p.split_whitespace() {
            if !cur.is_empty() && cur.len() + 1 + w.len() > width {
                lines.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

/// Pages of lines with a running header and a page-number footer.
pub fn paginate(lines: &[String], per_page: usize, header: &str) -> Vec<Vec<String>> {
    let chunks: Vec<&[String]> = lines.chunks(per_page).collect();
    let total = chunks.len();
    chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut page = vec![header.to_string()];
            page.extend(c.iter().cloned());
            page.push(format!("Page {} of {}", i + 1, total));
            page
        })
        .collect()
}
