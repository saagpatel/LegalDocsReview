use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ContractType {
    Nda,
    ServiceAgreement,
    Lease,
}

impl std::str::FromStr for ContractType {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "nda" => Ok(Self::Nda),
            "service_agreement" => Ok(Self::ServiceAgreement),
            "lease" => Ok(Self::Lease),
            _ => Err(()),
        }
    }
}

impl ContractType {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Nda => "Non-Disclosure Agreement",
            Self::ServiceAgreement => "Service Agreement",
            Self::Lease => "Lease Agreement",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionResponse {
    pub parties: Vec<String>,
    pub effective_date: Option<String>,
    pub termination_date: Option<String>,
    pub clauses: Vec<ExtractedClause>,
    pub contract_type: String,
    pub raw_json: String,
    /// How much of the contract was read. Missing in results made before this was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
    /// Clause types the model returned but whose quote is not in the contract. Only set on the
    /// copy handed to risk scoring, so the model counts them as present but not as evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed_types: Vec<String>,
}

/// How much of a contract a reading covered: the union of pages whose window named a clause.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Coverage {
    /// Pages in the contract. 0 when unknown.
    pub page_count: i32,
    /// Page numbers (from 1) in a window whose answer named at least one clause.
    pub read_pages: Vec<i32>,
    pub windows_total: i32,
    /// Windows that answered with valid JSON, also those that named no clause.
    pub windows_ok: i32,
    /// False when the stored PDF is gone and only unpaged text exists.
    pub paged: bool,
    /// True when every page (or, unpaged, the whole text) was read.
    pub complete: bool,
    /// Pages with no letters in them (a scanned page inside a normal PDF). They are never sent
    /// to the model, so they are never counted as read.
    #[serde(default)]
    pub empty_pages: Vec<i32>,
    /// Pages with only a few letters (a stamp, a page number). They were sent and count as read,
    /// but the line says they hold almost nothing.
    #[serde(default)]
    pub thin_pages: Vec<i32>,
    /// Page edges (page n into page n + 1) where a clause could be cut in two without any window
    /// seeing it whole.
    #[serde(default)]
    pub split_edges: Vec<i32>,
    /// Things the reading noticed that the reader should know, such as two dates that disagree.
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Coverage {
    /// The one line that heads every analysis and report.
    pub fn line(&self) -> String {
        if !self.paged {
            // Without stored pages nobody can say which parts were read, so it is never "complete".
            return if self.windows_ok < self.windows_total {
                "Read part of the stored text; pages could not be checked".to_string()
            } else {
                "Read the stored text; pages could not be checked".to_string()
            };
        }
        let mut line = if self.complete && self.every_part_answered() && self.empty_pages.is_empty() {
            let n = self.page_count;
            let what = if self.thin_pages.is_empty() { "Read all" } else { "Went through all" };
            format!("{what} {n} {}", if n == 1 { "page" } else { "pages" })
        } else {
            format!("Read pages {} of {}", page_ranges(&self.read_pages), self.page_count)
        };
        match self.empty_pages.as_slice() {
            [] => {}
            [p] => line = add_sentence(&line, &format!("Page {p} has no text; it may be a scan.")),
            many => line = add_sentence(&line, &format!("Pages {} have no text; they may be scans.", page_ranges(many))),
        }
        match self.thin_pages.as_slice() {
            [] => {}
            [p] => line = add_sentence(&line, &format!("Page {p} has very little text; it may be a scan.")),
            many => line = add_sentence(&line, &format!("Pages {} have very little text; they may be scans.", page_ranges(many))),
        }
        if !self.split_edges.is_empty() {
            line = add_sentence(&line, &format!(
                "A clause running over the edge after page {} may have been cut in two.",
                page_ranges(&self.split_edges)
            ));
        }
        for n in &self.notes {
            line = add_sentence(&line, n);
        }
        if !self.every_part_answered() {
            line = add_sentence(&line, "Part of the reading failed. Run the analysis again.");
        }
        line
    }

    /// An older app called a reading complete although a part of it had failed.
    pub fn every_part_answered(&self) -> bool {
        self.windows_ok >= self.windows_total
    }

    /// True only when every page was read and none of them holds almost nothing. Pages with only a
    /// stamp may be scans whose text was never read, so absence cannot be judged.
    pub fn is_whole(&self) -> bool {
        self.complete && self.every_part_answered() && self.thin_pages.is_empty()
    }
}

fn add_sentence(line: &str, sentence: &str) -> String {
    format!("{}. {sentence}", line.trim_end_matches('.'))
}

/// `[1,2,3,5,7,8]` becomes `1-3, 5, 7-8`.
pub fn page_ranges(pages: &[i32]) -> String {
    let mut sorted: Vec<i32> = pages.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let mut j = i;
        while j + 1 < sorted.len() && sorted[j + 1] == sorted[j] + 1 {
            j += 1;
        }
        parts.push(if j == i { sorted[i].to_string() } else { format!("{}-{}", sorted[i], sorted[j]) });
        i = j + 1;
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join(", ")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedClause {
    pub clause_type: String,
    pub title: String,
    pub text: String,
    pub section_reference: Option<String>,
    pub importance: String,
}

/// What models write in the place of a quote when they found none, as plain words.
const FILLERS: [&str; 27] = [
    "n a", "na", "nil", "none", "null", "unspecified", "not applicable", "not available", "not found", "not included",
    "not mentioned", "not present", "not provided", "not specified", "not stated", "no clause found", "none found",
    "none mentioned", "none provided", "none specified", "none stated", "not explicitly found", "not explicitly included",
    "not explicitly mentioned", "not explicitly provided", "not explicitly specified", "not explicitly stated",
];

impl ExtractedClause {
    /// Whether the answer holds words of a clause. An empty text or a filler such as "Not specified."
    /// does not show that the contract was read. Only words count, so "N/A" and "n.a." are the same.
    pub fn is_named(&self) -> bool {
        let text = self.text.to_lowercase();
        let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
        !words.is_empty() && !FILLERS.contains(&words.join(" ").as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskAssessmentResponse {
    pub overall_score: i32,
    pub risk_level: String,
    pub flags: Vec<RiskFlag>,
    pub summary: String,
}

const LEVELS: [&str; 3] = ["low", "medium", "high"];

/// The level a model's word stands for, such as "Very high risk", or `None` for a word the app does not
/// know. Of two levels, as in "low/medium" or "low to medium", it is the worse one.
pub fn level_named(word: &str) -> Option<&'static str> {
    let mut worst = None;
    let word = word.to_lowercase();
    let parts = word.split(|c: char| c.is_whitespace() || matches!(c, '/' | '-' | '\u{2013}' | '_' | '.'));
    for part in parts.filter(|part| !matches!(*part, "" | "risk" | "very" | "to")) {
        let level = match part {
            "low" | "minimal" | "minor" => 0,
            "medium" | "moderate" => 1,
            "high" | "severe" | "critical" | "extreme" => 2,
            _ => return None,
        };
        worst = worst.max(Some(level));
    }
    worst.map(|level: usize| LEVELS[level])
}

/// The level to show for a score. When the model's own word for it is worse, that one is shown.
pub fn level_of(score: i32, word: &str) -> &'static str {
    let from_score = match score {
        ..=33 => 0,
        34..=66 => 1,
        67.. => 2,
    };
    let from_word = level_named(word).and_then(|name| LEVELS.iter().position(|l| *l == name)).unwrap_or(0);
    LEVELS[from_score.max(from_word)]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskFlag {
    /// True when the model says this flag is about something the contract does NOT contain.
    /// Missing in answers that did not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about_absence: Option<bool>,
    pub category: String,
    pub severity: String,
    pub description: String,
    pub clause_reference: Option<String>,
    pub suggestion: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filler_is_not_a_named_clause() {
        let named = |text: &str| {
            ExtractedClause { clause_type: "other".into(), title: "T".into(), text: text.into(), section_reference: None, importance: "low".into() }.is_named()
        };
        for filler in ["", " \n", "-", "Not specified.", "not found", "N/A", "None", "null", "[Not specified]", "\"n/a\"", "N.A.", "None found", "None specified.", "Not  specified", "Not\nfound", "Not explicitly stated"] {
            assert!(!named(filler), "{filler:?}");
        }
        for clause in ["None of the pets may stay.", "Rent is not specified in this lease.", "No pets.", "None found on the premises may stay.", "Not explicitly stated uses are forbidden."] {
            assert!(named(clause), "{clause:?}");
        }
    }
}
