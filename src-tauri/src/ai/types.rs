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
    /// How much of the contract was read. Missing in results made before this was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
    /// Clause types the model returned but whose quote is not in the contract. Only set on the
    /// copy handed to risk scoring, so the model counts them as present but not as evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed_types: Vec<String>,
    /// Things in the model's answer that could not be read and were left out, in plain words.
    /// Shown with the result; never dropped silently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
}

/// How much of a contract a reading covered: the union of pages whose window returned valid JSON.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Coverage {
    /// Pages in the contract. 0 when unknown.
    pub page_count: i32,
    /// Page numbers (from 1) that a successful window contained.
    pub read_pages: Vec<i32>,
    pub windows_total: i32,
    pub windows_ok: i32,
    /// False when the stored PDF is gone and only unpaged text exists.
    pub paged: bool,
    /// True when every page (or, unpaged, the whole text) was read.
    pub complete: bool,
    /// Pages with no letters in them (a scanned page inside a normal PDF). They are never sent
    /// to the model, so they are never counted as read.
    #[serde(default)]
    pub empty_pages: Vec<i32>,
}

impl Coverage {
    /// The one line that heads every analysis and report.
    pub fn line(&self) -> String {
        if !self.paged {
            return if self.complete {
                "Read the whole text".to_string()
            } else {
                "Read part of the text".to_string()
            };
        }
        if self.complete && self.empty_pages.is_empty() {
            let n = self.page_count;
            return format!("Read all {n} {}", if n == 1 { "page" } else { "pages" });
        }
        let mut line = format!("Read pages {} of {}", page_ranges(&self.read_pages), self.page_count);
        match self.empty_pages.as_slice() {
            [] => {}
            [p] => line.push_str(&format!(". Page {p} has no text; it may be a scan.")),
            many => line.push_str(&format!(". Pages {} have no text; they may be scans.", page_ranges(many))),
        }
        line
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskAssessmentResponse {
    pub overall_score: i32,
    pub risk_level: String,
    pub flags: Vec<RiskFlag>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskFlag {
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
    fn a_result_stored_by_an_older_build_still_reads() {
        let old = r#"{"parties":["A"],"effective_date":null,"termination_date":null,
            "clauses":[{"clause_type":"rent_and_payment","title":"Rent","text":"Rent is due.","section_reference":null,"importance":"high"}],
            "contract_type":"lease","raw_json":"{\"clauses\":[]}"}"#;
        let e: ExtractionResponse = serde_json::from_str(old).unwrap();
        assert_eq!(e.clauses.len(), 1);
        assert!(e.coverage.is_none());
        assert!(e.unconfirmed_types.is_empty());
        // And what is written now no longer carries raw_json.
        assert!(!serde_json::to_string(&e).unwrap().contains("raw_json"));
    }
}
