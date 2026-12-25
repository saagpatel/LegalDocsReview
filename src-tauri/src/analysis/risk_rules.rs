use crate::ai::{ContractType, ExtractionResponse, RiskFlag};

/// Appended to a model flag on a part reading that does not say whether it is about an absence.
pub const UNCHECKED_NOTE: &str = " (Not checked against the whole contract.)";

/// On a part reading, absence proves nothing. The model says per flag whether it is about
/// something the contract does not contain (`about_absence`): those flags are dropped, and nothing
/// else is judged by its wording. A flag that did not say is kept and labelled.
/// Returns the flags that were left out, so the summary and the report can name them.
pub fn limit_to_part_reading(flags: &mut Vec<RiskFlag>) -> Vec<RiskFlag> {
    let (left_out, kept): (Vec<RiskFlag>, Vec<RiskFlag>) =
        std::mem::take(flags).into_iter().partition(|f| f.about_absence == Some(true));
    *flags = kept;
    for f in flags.iter_mut().filter(|f| f.about_absence.is_none()) {
        if !f.description.ends_with(UNCHECKED_NOTE) {
            f.description.push_str(UNCHECKED_NOTE);
        }
    }
    left_out
}

/// Appended to a flag that seems to say an unconfirmed clause is missing, but does not say whether
/// it is about something missing at all.
pub const UNCONFIRMED_NOTE: &str = " (The model did return a clause of this kind, but its quote is not confirmed.)";

/// The first words by which a flag names a clause type. None for `other` and unknown types.
fn names_of(clause_type: &str) -> &'static [&'static str] {
    match clause_type {
        "governing_law" => &["governing law", "jurisdiction", "choice of law"],
        "term_and_duration" | "lease_term" => &["duration", "lease term", "term of"],
        "term_and_termination" | "termination_and_renewal" => &["terminat", "renewal"],
        "rent_and_payment" | "payment_terms" => &["rent", "payment"],
        "security_deposit" => &["security deposit", "deposit"],
        "maintenance_and_repairs" => &["maintenance", "repair"],
        "insurance_requirements" => &["insurance"],
        "limitation_of_liability" => &["limitation of liability", "liability limit", "liability cap"],
        "indemnification" => &["indemnif", "indemnit"],
        "intellectual_property" => &["intellectual property", "ip ownership"],
        "definition_of_confidential_info" | "confidentiality" | "obligations_of_receiving_party" => &["confidential"],
        "exclusions" => &["exclusion"],
        "default_and_remedies" | "remedies" => &["remed", "default"],
        "dispute_resolution" => &["dispute", "arbitration"],
        "warranties" => &["warrant"],
        "premises_description" => &["premises description", "description of the premises"],
        "scope_of_services" => &["scope of"],
        "use_restrictions" => &["use restriction"],
        "non_solicitation" => &["non-solicit", "solicit"],
        "return_of_materials" => &["return of"],
        _ => &[],
    }
}

/// True when a flag speaks of the clause itself: its name stands right behind a "no" or "missing",
/// or right before "clause" or "provision". "No cap on late payments" is not about a payment clause.
fn speaks_of_clause(description: &str, clause_type: &str) -> bool {
    let words: Vec<String> = description
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let is = |word: &String, any: &[&str]| any.contains(&word.as_str());
    (0..words.len()).any(|i| {
        let named = names_of(clause_type).iter().any(|name| words[i..].join(" ").starts_with(name));
        named
            && (words[i.saturating_sub(3)..i].iter().any(|w| is(w, &["no", "missing", "lacks", "lacking", "without", "absent"]))
                || words[i..].iter().take(5).any(|w| is(w, &["clause", "provision", "section"])))
    })
}

/// The model was not shown the clauses that are not confirmed, so when it says that such a clause is
/// missing, that proves nothing. Only those flags are left out, and returned: the model must have
/// marked the flag as being about something missing, and the flag must speak of that clause and of
/// no confirmed one. One that did not say is kept with a note. In doubt a flag stays.
pub fn leave_out_unconfirmed(flags: &mut Vec<RiskFlag>, unconfirmed: &[String], confirmed: &[&str]) -> Vec<RiskFlag> {
    let about = |f: &RiskFlag| {
        unconfirmed.iter().any(|t| speaks_of_clause(&f.description, t)) && !confirmed.iter().any(|t| speaks_of_clause(&f.description, t))
    };
    let (left_out, mut kept): (Vec<RiskFlag>, Vec<RiskFlag>) =
        std::mem::take(flags).into_iter().partition(|f| f.about_absence == Some(true) && about(f));
    for f in kept.iter_mut().filter(|f| f.about_absence.is_none()) {
        if about(f) {
            f.description.push_str(UNCONFIRMED_NOTE);
        }
    }
    *flags = kept;
    left_out
}

/// Rule-based flags. Every flag here says a clause is missing, so none is produced unless the
/// whole contract was read.
pub fn apply_rules(extraction: &ExtractionResponse, contract_type: &ContractType, complete: bool) -> Vec<RiskFlag> {
    let mut flags = Vec::new();
    if !complete {
        return flags;
    }

    // Universal rules
    check_missing_governing_law(extraction, &mut flags);
    check_no_termination_clause(extraction, &mut flags);

    // Contract-type-specific rules
    match contract_type {
        ContractType::Nda => apply_nda_rules(extraction, &mut flags),
        ContractType::ServiceAgreement => apply_service_rules(extraction, &mut flags),
        ContractType::Lease => apply_lease_rules(extraction, &mut flags),
    }

    flags
}

fn check_missing_governing_law(extraction: &ExtractionResponse, flags: &mut Vec<RiskFlag>) {
    let has_governing_law = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "governing_law");

    if !has_governing_law {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "governing_law".to_string(),
            severity: "medium".to_string(),
            description: "No governing law clause found. Disputes may be harder to resolve without a specified jurisdiction.".to_string(),
            clause_reference: None,
            suggestion: Some("Add a governing law clause specifying the applicable jurisdiction.".to_string()),
        });
    }
}

fn check_no_termination_clause(extraction: &ExtractionResponse, flags: &mut Vec<RiskFlag>) {
    let has_termination = extraction
        .clauses
        .iter()
        .any(|c| {
            c.clause_type.contains("termination")
                || c.clause_type.contains("term_and")
                || c.clause_type.contains("lease_term")
        });

    if !has_termination {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "termination".to_string(),
            severity: "high".to_string(),
            description: "No termination clause found. Without clear termination terms, exiting this agreement may be difficult.".to_string(),
            clause_reference: None,
            suggestion: Some("Add explicit termination provisions including notice period and termination for cause/convenience.".to_string()),
        });
    }
}

fn apply_nda_rules(extraction: &ExtractionResponse, flags: &mut Vec<RiskFlag>) {
    let has_exclusions = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "exclusions");

    if !has_exclusions {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "confidentiality".to_string(),
            severity: "high".to_string(),
            description: "No exclusions to confidential information defined. This could mean publicly available information is improperly classified as confidential.".to_string(),
            clause_reference: None,
            suggestion: Some("Add standard exclusions: publicly available info, independently developed info, info received from third parties.".to_string()),
        });
    }

    let has_duration = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "term_and_duration");

    if !has_duration && extraction.termination_date.is_none() {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "termination".to_string(),
            severity: "medium".to_string(),
            description: "NDA has no specified duration or expiration. Confidentiality obligations may be perpetual.".to_string(),
            clause_reference: None,
            suggestion: Some("Specify a reasonable duration for confidentiality obligations (typically 2-5 years).".to_string()),
        });
    }
}

fn apply_service_rules(extraction: &ExtractionResponse, flags: &mut Vec<RiskFlag>) {
    let has_indemnification = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "indemnification");

    if !has_indemnification {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "indemnification".to_string(),
            severity: "high".to_string(),
            description: "No indemnification clause found. Without indemnification, there is no protection against third-party claims.".to_string(),
            clause_reference: None,
            suggestion: Some("Add mutual indemnification with reasonable caps tied to contract value.".to_string()),
        });
    }

    let has_liability_limit = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "limitation_of_liability");

    if !has_liability_limit {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "liability".to_string(),
            severity: "high".to_string(),
            description: "No limitation of liability clause found. Exposure to damages is potentially unlimited.".to_string(),
            clause_reference: None,
            suggestion: Some("Add a limitation of liability clause capping damages (typically 1-2x annual contract value).".to_string()),
        });
    }

    let has_ip = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "intellectual_property");

    if !has_ip {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "other".to_string(),
            severity: "medium".to_string(),
            description: "No intellectual property clause found. IP ownership of deliverables may be unclear.".to_string(),
            clause_reference: None,
            suggestion: Some("Add clear IP assignment or licensing terms for work product.".to_string()),
        });
    }
}

fn apply_lease_rules(extraction: &ExtractionResponse, flags: &mut Vec<RiskFlag>) {
    let has_security_deposit = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "security_deposit");

    if !has_security_deposit {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "payment".to_string(),
            severity: "medium".to_string(),
            description: "No security deposit clause found. Terms for deposit handling and return are undefined.".to_string(),
            clause_reference: None,
            suggestion: Some("Add security deposit terms including amount, conditions for withholding, and return timeline.".to_string()),
        });
    }

    let has_maintenance = extraction
        .clauses
        .iter()
        .any(|c| c.clause_type == "maintenance_and_repairs");

    if !has_maintenance {
        flags.push(RiskFlag {
            about_absence: Some(true),
            category: "other".to_string(),
            severity: "medium".to_string(),
            description: "No maintenance and repairs clause found. Responsibilities for property upkeep are unclear.".to_string(),
            clause_reference: None,
            suggestion: Some("Define maintenance responsibilities for both landlord and tenant.".to_string()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ExtractedClause;

    fn make_extraction(clauses: Vec<&str>) -> ExtractionResponse {
        ExtractionResponse {
            parties: vec!["A".into(), "B".into()],
            effective_date: None,
            termination_date: None,
            clauses: clauses
                .into_iter()
                .map(|ct| ExtractedClause {
                    clause_type: ct.to_string(),
                    title: ct.to_string(),
                    text: "test text".to_string(),
                    section_reference: None,
                    importance: "medium".to_string(),
                })
                .collect(),
            contract_type: "nda".to_string(),
            raw_json: "{}".to_string(),
            coverage: None,
            unconfirmed_types: Vec::new(),
        }
    }

    #[test]
    fn a_part_reading_raises_no_missing_flag_at_all() {
        for ct in [ContractType::Nda, ContractType::ServiceAgreement, ContractType::Lease] {
            let ext = make_extraction(vec![]);
            assert!(apply_rules(&ext, &ct, false).is_empty());
            assert!(!apply_rules(&ext, &ct, true).is_empty());
        }
    }

    fn flag(description: &str, absence: Option<bool>) -> RiskFlag {
        RiskFlag {
            about_absence: absence,
            category: "other".into(),
            severity: "medium".into(),
            description: description.into(),
            clause_reference: None,
            suggestion: None,
        }
    }

    #[test]
    fn a_part_reading_filters_on_the_models_own_field_not_on_words() {
        let mut flags = vec![
            flag("There is no indemnification clause", Some(true)),
            flag("The agreement omits any cap", Some(true)),
            flag("Tenant defaults after one missing payment", Some(false)),
            flag("Late fees are 10 percent a month", None),
        ];
        assert_eq!(limit_to_part_reading(&mut flags).len(), 2);
        let text: Vec<&str> = flags.iter().map(|f| f.description.as_str()).collect();
        assert_eq!(text.len(), 2, "{text:?}");
        assert_eq!(text[0], "Tenant defaults after one missing payment");
        assert!(text[1].ends_with(UNCHECKED_NOTE), "a flag without the field is kept and labelled: {text:?}");
    }

    #[test]
    fn only_a_flag_that_calls_an_unconfirmed_clause_missing_is_left_out() {
        let left = |unconfirmed: &str, confirmed: &[&str], description: &str, absence: Option<bool>| {
            let mut flags = vec![flag(description, absence)];
            let left = leave_out_unconfirmed(&mut flags, &[unconfirmed.to_string()], confirmed);
            assert_eq!(left.len() + flags.len(), 1);
            (left.len() == 1, flags.first().is_some_and(|f| f.description.ends_with(UNCONFIRMED_NOTE)))
        };
        for (kind, description) in [
            ("governing_law", "No governing law clause found."),
            ("insurance_requirements", "The insurance requirements clause is missing."),
            ("term_and_termination", "The contract lacks termination terms."),
        ] {
            assert_eq!(left(kind, &[], description, Some(true)), (true, false), "{description}");
            assert_eq!(left(kind, &[], description, None), (false, true), "kept with a note: {description}");
            assert_eq!(left(kind, &[], description, Some(false)), (false, false), "{description}");
        }
        for (kind, confirmed, description) in [
            ("rent_and_payment", &[][..], "There is currently no cap on the Tenant's liability."),
            ("payment_terms", &[], "The Provider's liability is unlimited, also for late payment by its suppliers."),
            ("payment_terms", &[], "There is no cap on interest for a late payment."),
            ("other", &[], "The Landlord may enter at any time without notice."),
            ("", &[], "No indemnification clause found."),
            ("payment_terms", &["indemnification"], "No indemnification clause covers a payment to third parties."),
        ] {
            for absence in [Some(true), Some(false), None] {
                assert_eq!(left(kind, confirmed, description, absence), (false, false), "{kind}: {description}");
            }
        }
    }

    #[test]
    fn test_missing_governing_law_flagged() {
        let ext = make_extraction(vec!["confidentiality"]);
        let flags = apply_rules(&ext, &ContractType::Nda, true);
        assert!(flags.iter().any(|f| f.category == "governing_law"));
    }

    #[test]
    fn test_governing_law_present_no_flag() {
        let ext = make_extraction(vec!["governing_law", "term_and_duration", "exclusions"]);
        let flags = apply_rules(&ext, &ContractType::Nda, true);
        assert!(!flags.iter().any(|f| f.category == "governing_law"));
    }

    #[test]
    fn test_nda_missing_exclusions() {
        let ext = make_extraction(vec!["governing_law", "term_and_duration"]);
        let flags = apply_rules(&ext, &ContractType::Nda, true);
        assert!(flags.iter().any(|f| f.category == "confidentiality"));
    }

    #[test]
    fn test_service_missing_indemnification() {
        let ext = make_extraction(vec!["scope_of_services", "governing_law", "term_and_termination"]);
        let flags = apply_rules(&ext, &ContractType::ServiceAgreement, true);
        assert!(flags.iter().any(|f| f.category == "indemnification"));
        assert!(flags.iter().any(|f| f.category == "liability"));
    }

    #[test]
    fn test_lease_missing_deposit() {
        let ext = make_extraction(vec!["premises_description", "rent_and_payment", "lease_term", "governing_law"]);
        let flags = apply_rules(&ext, &ContractType::Lease, true);
        assert!(flags.iter().any(|f| f.category == "payment"));
    }
}
