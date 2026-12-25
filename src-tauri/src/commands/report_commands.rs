use std::io::Write;
use std::sync::Arc;
use tauri::State;

use crate::ai::{create_provider, page_ranges, AiProvider, ExtractionResponse, RiskAssessmentResponse};
use crate::analysis::{self, verify};
use crate::data_folder::DataFolder;
use crate::db::Database;
use crate::db::{extractions, reports, risk_assessments};
use crate::documents::report_files::REPORTS;
use crate::error::{AppError, AppResult};
use crate::quote_match::Lookup;

#[tauri::command]
pub async fn generate_report(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<reports::Report> {
    let provider = create_provider(&db)?;
    let report_content = compose_report(&db, provider, &document_id).await?;

    let conn = db.conn.lock().expect("db lock poisoned");
    save_report(&conn, db.folder(), &document_id, &report_content)
}

/// Saves a report and writes its text file: after an error there is neither, or the message
/// names the file that could not be removed. The file is named after the whole report id, and an
/// existing file is never replaced. It is made and removed in the open folder, wherever its path leads.
fn save_report(conn: &rusqlite::Connection, folder: &DataFolder, document_id: &str, content: &str) -> AppResult<reports::Report> {
    let files = folder.folder_or_create(REPORTS)?;
    let tx = conn.unchecked_transaction()?;
    let report = reports::insert(&tx, document_id, "full_analysis", content, "text")?;
    let name = format!("report_{}.txt", report.id);
    let mut file = files.create(&name)?;
    let saved = file.write_all(content.as_bytes()).map_err(AppError::from).and_then(|()| Ok(tx.commit()?));
    drop(file);
    match saved {
        Ok(()) => Ok(report),
        Err(error) => Err(match files.remove(&name) {
            Ok(()) => error,
            Err(left) => AppError::Validation(format!("{error}. The report file could not be removed: {} ({left})", folder.name_of(&format!("{REPORTS}/{name}")))),
        }),
    }
}

/// The text of a report: one stored reading, its quotes checked against the contract, and a summary
/// written from the confirmed clauses and the stored risk result.
async fn compose_report(db: &Database, provider: Arc<dyn AiProvider>, document_id: &str) -> AppResult<String> {
    analysis::backfill_pages(db, document_id).await;
    let (extraction_data, risk_data, pages) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let (extraction, risk) = load_reading(&conn, document_id)?;
        (extraction, risk, analysis::pages_to_read(&conn, document_id)?.0)
    };

    let extraction: ExtractionResponse = serde_json::from_str(&extraction_data)
        .map_err(|e| AppError::AiProvider(format!("Failed to parse extraction: {e}")))?;
    let risk = RiskAssessmentResponse {
        overall_score: risk_data.overall_score,
        risk_level: risk_data.risk_level.clone(),
        flags: serde_json::from_str(&risk_data.flags).unwrap_or_default(),
        summary: risk_data.summary.clone().unwrap_or_default(),
    };
    let left_out: Vec<crate::ai::RiskFlag> = risk_data
        .left_out_flags
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();

    // The model that writes the summary gets the other model's own words, without the paragraph that
    // names the unconfirmed clauses.
    let mut for_summary = risk.clone();
    if let (Some(1..), Some((_, own))) = (risk_data.unconfirmed_clauses, risk.summary.split_once("\n\n")) {
        for_summary.summary = own.to_string();
    }

    let checks = verify::check_clauses(&pages, &extraction.clauses);
    let seen = verify::confirmed_only(&extraction, &checks);
    let summary = if seen.clauses.is_empty() && !extraction.clauses.is_empty() {
        "No summary was written, because none of the quotes could be confirmed in the contract.".to_string()
    } else {
        provider.generate_summary(&seen, &for_summary).await?
    };
    Ok(build_report_content(&extraction, &checks, &risk, risk_data.unconfirmed_clauses, &left_out, &summary))
}

/// Whether the quote is in the contract and where, then the quote between the words around it.
fn quote_lines(check: Option<&Lookup>, quote: &str) -> String {
    let place = match check {
        Some(Lookup::Found(place)) => place,
        Some(Lookup::TooShort) => return format!("Not checked: too short to confirm.\n  Text: {quote}"),
        Some(Lookup::OtherMark(place)) => {
            let pages: Vec<i32> = place.spans.iter().filter(|s| s.page > 0).map(|s| s.page as i32).collect();
            let at = if pages.is_empty() { String::new() } else { format!(" (page {})", page_ranges(&pages)) };
            return format!("Not confirmed. These words {}{at}\n  Text: {quote}", verify::OTHER_MARK);
        }
        Some(Lookup::Missing) | None => return format!("Not confirmed. These words were not found in the contract.\n  Text: {quote}"),
    };
    let pages: Vec<i32> = place.spans.iter().filter(|s| s.page > 0).map(|s| s.page as i32).collect();
    let first = if place.several { "first found on " } else { "" };
    let mut lines = match pages.as_slice() {
        [] => "In the contract (page not known)".to_string(),
        [p] => format!("In the contract, {first}page {p}"),
        many => format!("In the contract, {first}pages {}", page_ranges(many)),
    };
    if !place.skipped.is_empty() {
        lines.push_str(&format!("\n  Skipped at the page edge: \"{}\"", place.skipped.join("\", \"")));
    }
    if let Some(before) = &place.before {
        lines.push_str(&format!("\n  Words just before it in the contract: \"{before}\""));
    }
    lines.push_str(&format!("\n  Text: {quote}"));
    if let Some(after) = &place.after {
        lines.push_str(&format!("\n  Words just after it in the contract: \"{after}\""));
    }
    lines
}

/// The newest risk result and the extraction it was made from, so a report always describes one
/// reading. (The newest extraction may belong to a later reading whose risk step failed.)
fn load_reading(
    conn: &rusqlite::Connection,
    document_id: &str,
) -> AppResult<(String, risk_assessments::RiskAssessment)> {
    let risks = risk_assessments::get_by_document(conn, document_id)?;
    let risk = risks.first().ok_or_else(|| {
        AppError::NotFound("No risk assessment found. Run analysis first.".to_string())
    })?;
    let ext = extractions::get_by_id(conn, &risk.extraction_id).map_err(|e| match e {
        AppError::NotFound(_) => AppError::NotFound(
            "The reading this risk result was made from is no longer stored, so no report can be made from it. Run the analysis again.".to_string(),
        ),
        other => other,
    })?;
    Ok((ext.extracted_data, risk.clone()))
}

fn build_report_content(
    extraction: &ExtractionResponse,
    checks: &[Lookup],
    risk: &RiskAssessmentResponse,
    left_out_of_score: Option<i32>,
    left_out: &[crate::ai::RiskFlag],
    summary: &str,
) -> String {
    let mut content = String::new();

    content.push_str("═══════════════════════════════════════════════════\n");
    content.push_str("        LEGAL DOCUMENT REVIEW REPORT\n");
    content.push_str("═══════════════════════════════════════════════════\n\n");

    let coverage = match &extraction.coverage {
        Some(c) => c.line(),
        None => "Coverage unknown".to_string(),
    };
    content.push_str(&format!("{coverage}\n"));
    let confirmed = checks.iter().filter(|c| verify::is_confirmed(c)).count();
    let left_out_clauses = checks.len() - confirmed;
    if !checks.is_empty() {
        content.push_str(&format!(
            "Quotes confirmed in the contract: {confirmed} of {}. The check compares words. It does not judge what a clause means or whether its type is right, and it does not check parties and dates.\n\
             A quote may leave out words before or after it, such as \"not\" or an exception. Read the page.\n",
            checks.len()
        ));
    }
    if left_out_clauses > 0 {
        content.push_str(&format!(
            "Not confirmed does not mean false; look for it in the contract. The summary leaves out {left_out_clauses} clause(s) that are not confirmed.\n"
        ));
    }
    let has_pages = checks.iter().any(|c| matches!(c, Lookup::Found(p) if p.spans.iter().any(|s| s.page > 0)));
    if has_pages && extraction.coverage.as_ref().is_some_and(|c| !c.paged) {
        content.push_str("The pages were stored after this reading, so page numbers are known now.\n");
    }
    content.push('\n');

    content.push_str("EXECUTIVE SUMMARY\n");
    content.push_str("─────────────────\n");
    content.push_str(summary);
    content.push_str("\n\n");

    content.push_str("KEY PARTIES\n");
    content.push_str("───────────\n");
    for party in &extraction.parties {
        content.push_str(&format!("  • {party}\n"));
    }
    content.push('\n');

    if let Some(date) = &extraction.effective_date {
        content.push_str(&format!("Effective Date: {date}\n"));
    }
    if let Some(date) = &extraction.termination_date {
        content.push_str(&format!("Termination Date: {date}\n"));
    }
    content.push('\n');

    content.push_str("EXTRACTED CLAUSES\n");
    content.push_str("─────────────────\n");
    for (i, clause) in extraction.clauses.iter().enumerate() {
        let ref_str = clause.section_reference.as_deref().unwrap_or("N/A");
        content.push_str(&format!(
            "\n[{}] {} (Ref: {})\n  Importance: {}\n  Quote: {}\n",
            clause.clause_type.to_uppercase(),
            clause.title,
            ref_str,
            clause.importance,
            quote_lines(checks.get(i), &clause.text)
        ));
    }
    content.push('\n');

    content.push_str("RISK ASSESSMENT\n");
    content.push_str("───────────────\n");
    content.push_str(&format!(
        "Overall Score: {}/100 ({})\n\n",
        risk.overall_score,
        risk.risk_level.to_uppercase()
    ));

    match left_out_of_score {
        None => content.push_str("This score was made before quotes were checked, so it and its flags may count clauses that are not confirmed. Run the analysis again for a new one.\n\n"),
        Some(n @ 1..) => content.push_str(&format!(
            "The model did not see {n} of {} clauses when it gave this score, because they are not confirmed.\n\n",
            extraction.clauses.len()
        )),
        Some(_) => {}
    }
    // The check has become stricter since some scores were made.
    if left_out_of_score.is_some_and(|n| n as usize != left_out_clauses) {
        content.push_str(&format!(
            "The check of the quotes has changed since this score was made. Today {left_out_clauses} clause(s) are not confirmed, so the score may rest on other clauses than those confirmed now. Run the analysis again for a new one.\n\n"
        ));
    }

    if !risk.flags.is_empty() {
        content.push_str("Risk Flags:\n");
        for flag in &risk.flags {
            let ref_str = flag.clause_reference.as_deref().unwrap_or("General");
            content.push_str(&format!(
                "\n  [{} - {}] {}\n    Ref: {}\n",
                flag.severity.to_uppercase(),
                flag.category.to_uppercase(),
                flag.description,
                ref_str,
            ));
            if let Some(suggestion) = &flag.suggestion {
                content.push_str(&format!("    Suggestion: {suggestion}\n"));
            }
        }
    }

    if !left_out.is_empty() {
        content.push_str(&format!(
            "\nNot counted, because some of the contract could not be read ({}):\n",
            left_out.len()
        ));
        for flag in left_out.iter() {
            content.push_str(&format!("\n  [{}] {}\n", flag.category.to_uppercase(), flag.description));
        }
    }

    content.push_str("\n═══════════════════════════════════════════════════\n");
    content.push_str("Generated by Legal Document Review Assistant\n");

    content
}

#[tauri::command]
pub async fn get_reports(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Vec<reports::Report>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    reports::list_by_document(&conn, &document_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Coverage;

    fn extraction(coverage: Option<Coverage>) -> ExtractionResponse {
        ExtractionResponse {
            parties: vec!["A".into()],
            effective_date: None,
            termination_date: None,
            clauses: vec![],
            contract_type: "lease".into(),
            raw_json: String::new(),
            coverage,
            unconfirmed_types: vec![],
        }
    }

    fn risk() -> RiskAssessmentResponse {
        RiskAssessmentResponse { overall_score: 10, risk_level: "low".into(), flags: vec![], summary: String::new() }
    }

    #[test]
    fn a_report_file_has_the_whole_id_in_its_name_and_only_its_owner_can_read_it() {
        let (db, doc) = two_readings();
        let dir = tempfile::tempdir().unwrap();
        let folder = DataFolder::open(dir.path()).unwrap();
        let report = save_report(&db.conn.lock().unwrap(), &folder, &doc, "The rent is due.").unwrap();
        let path = dir.path().join("reports").join(format!("report_{}.txt", report.id));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "The rent is due.");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_report_that_cannot_be_saved_leaves_neither_a_file_nor_a_row() {
        let (db, doc) = two_readings();
        let dir = tempfile::tempdir().unwrap();
        let conn = db.conn.lock().unwrap();
        // The commit is refused, after the file was written.
        conn.execute_batch(
            "CREATE TABLE late (id TEXT REFERENCES documents(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER no AFTER INSERT ON reports BEGIN INSERT INTO late VALUES ('nobody'); END;",
        )
        .unwrap();
        let (folder, reports) = (DataFolder::open(dir.path()).unwrap(), dir.path().join("reports"));
        assert!(save_report(&conn, &folder, &doc, "The rent is due.").is_err());
        assert_eq!(std::fs::read_dir(&reports).unwrap().count(), 0);
        conn.execute_batch("DROP TRIGGER no;").unwrap();
        // The folder cannot be made, because a file has its name.
        std::fs::remove_dir(&reports).unwrap();
        std::fs::write(&reports, "").unwrap();
        assert!(save_report(&conn, &folder, &doc, "The rent is due.").is_err());
        assert!(reports::list_by_document(&conn, &doc).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_report_goes_into_the_open_folder_wherever_the_path_leads() {
        let (db, doc) = two_readings();
        let dir = tempfile::tempdir().unwrap();
        let [first, away] = ["first", "away"].map(|name| dir.path().join(name));
        std::fs::create_dir(&first).unwrap();
        let folder = DataFolder::open(&first).unwrap();
        // Another installation is there now.
        std::fs::rename(&first, &away).unwrap();
        std::fs::create_dir_all(first.join("reports")).unwrap();
        let files = |folder: &std::path::Path| std::fs::read_dir(folder.join("reports")).unwrap().count();
        let conn = db.conn.lock().unwrap();
        save_report(&conn, &folder, &doc, "The rent is due.").unwrap();
        assert_eq!((files(&away), files(&first)), (1, 0));
        conn.execute_batch(
            "CREATE TABLE late (id TEXT REFERENCES documents(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER no AFTER INSERT ON reports BEGIN INSERT INTO late VALUES ('nobody'); END;",
        )
        .unwrap();
        let error = save_report(&conn, &folder, &doc, "The rent is due.").unwrap_err().to_string();
        assert!(!error.contains("could not be removed"), "{error}");
        assert_eq!((files(&away), files(&first)), (1, 0));
    }

    #[test]
    fn the_report_opens_with_the_coverage_line() {
        let full = Coverage { page_count: 40, read_pages: vec![], windows_total: 2, windows_ok: 2, paged: true, complete: true, empty_pages: vec![], thin_pages: vec![], split_edges: vec![], notes: vec![] };
        let part = Coverage { read_pages: vec![1, 2, 3], complete: false, ..full.clone() };
        let a = build_report_content(&extraction(Some(full)), &[], &risk(), Some(0), &[], "s");
        let b = build_report_content(&extraction(Some(part)), &[], &risk(), Some(0), &[], "s");
        let c = build_report_content(&extraction(None), &[], &risk(), Some(0), &[], "s");
        assert!(a.contains("\nRead all 40 pages\n"));
        assert!(b.contains("\nRead pages 1-3 of 40\n"));
        assert!(c.contains("\nCoverage unknown\n"));
        // The line comes before the summary.
        assert!(a.find("Read all 40 pages").unwrap() < a.find("EXECUTIVE SUMMARY").unwrap());
    }

    #[test]
    fn flags_left_out_of_a_part_reading_are_listed_under_their_own_heading() {
        let flag = crate::ai::RiskFlag {
            about_absence: Some(true),
            category: "indemnification".into(),
            severity: "high".into(),
            description: "There is no indemnification clause.".into(),
            clause_reference: None,
            suggestion: None,
        };
        let with = build_report_content(&extraction(None), &[], &risk(), Some(0), &[flag], "s");
        assert!(with.contains("Not counted, because some of the contract could not be read (1):"));
        assert!(with.contains("There is no indemnification clause."));
        let without = build_report_content(&extraction(None), &[], &risk(), Some(0), &[], "s");
        assert!(!without.contains("Not counted"));
    }

    fn two_readings() -> (crate::db::Database, String) {
        use crate::db::{documents, Database};
        let db = Database::in_memory().unwrap();
        let conn = db.conn.lock().unwrap();
        let doc = documents::insert(
            &conn,
            &documents::CreateDocument {
                filename: "l.pdf".into(),
                original_path: "l.pdf".into(),
                stored_path: "l.pdf".into(),
                file_hash: "h".into(),
                file_size: 1,
                contract_type: "lease".into(),
            },
        )
        .unwrap();
        let add_ext = |line: &str, complete: bool| {
            let cov = Coverage { page_count: 40, read_pages: if complete { (1..=40).collect() } else { vec![1, 2] }, windows_total: 1, windows_ok: 1, paged: true, complete, empty_pages: vec![], thin_pages: vec![], split_edges: vec![], notes: vec![] };
            let mut e = extraction(Some(cov));
            e.parties = vec![line.into()];
            extractions::insert(&conn, &extractions::CreateExtraction {
                document_id: doc.id.clone(),
                ai_provider: "fake".into(),
                ai_model: None,
                contract_type: "lease".into(),
                extracted_data: serde_json::to_string(&e).unwrap(),
                confidence_score: None,
                processing_time_ms: None,
            }).unwrap()
        };
        let part = add_ext("part reading", false);
        risk_assessments::insert(&conn, &risk_assessments::CreateRiskAssessment {
            document_id: doc.id.clone(),
            extraction_id: part.id.clone(),
            overall_score: 33,
            risk_level: "low".into(),
            flags: "[]".into(),
            left_out_flags: None,
            unconfirmed_clauses: 0,
            summary: None,
            ai_provider: "fake".into(),
        }).unwrap();
        // A later full reading whose risk step failed: it has no risk result.
        add_ext("full reading", true);
        drop(conn);
        (db, doc.id)
    }

    #[test]
    fn a_report_describes_the_reading_its_risk_result_belongs_to() {
        let (db, doc) = two_readings();
        let conn = db.conn.lock().unwrap();
        let (data, ra) = load_reading(&conn, &doc).unwrap();
        let ext: ExtractionResponse = serde_json::from_str(&data).unwrap();
        assert_eq!(ext.parties, vec!["part reading".to_string()], "not the newer full reading");
        assert_eq!(ra.overall_score, 33);
        let report = build_report_content(&ext, &[], &risk(), Some(0), &[], "s");
        assert!(report.contains("Read pages 1-2 of 40"), "{report}");
        assert!(!report.contains("Read all 40 pages"));
    }

    #[test]
    fn a_missing_extraction_is_said_not_guessed() {
        let (db, doc) = two_readings();
        let conn = db.conn.lock().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF; DELETE FROM extractions WHERE extracted_data LIKE '%part reading%';").unwrap();
        let err = load_reading(&conn, &doc).unwrap_err();
        assert!(err.to_string().contains("no longer stored"), "{err}");
    }

    /// Writes the clause titles it was shown into the summary.
    struct Titles;

    #[async_trait::async_trait]
    impl AiProvider for Titles {
        fn name(&self) -> &str { "fake" }
        async fn extract_clauses(&self, _t: &str, _c: &crate::ai::ContractType) -> AppResult<ExtractionResponse> { unreachable!() }
        async fn score_risk(&self, _e: &ExtractionResponse, _c: &crate::ai::ContractType) -> AppResult<RiskAssessmentResponse> { unreachable!() }
        async fn generate_summary(&self, e: &ExtractionResponse, r: &RiskAssessmentResponse) -> AppResult<String> {
            Ok(format!("Told: {} Shown: {}.", r.summary, e.clauses.iter().map(|c| c.title.as_str()).collect::<Vec<_>>().join(", ")))
        }
    }

    async fn report_with(quotes: &[(&str, &str)], left_out_of_score: Option<i32>) -> String {
        let db = crate::db::Database::in_memory().unwrap();
        let pages = vec![vec!["Rent is due on the first day of".to_string()], vec!["each month. No pets are allowed.".to_string()]];
        let doc = crate::testsupport::ingest(&db, "report", &pages, "lease");
        {
            let conn = db.conn.lock().unwrap();
            let mut e = extraction(None);
            e.clauses = quotes.iter().map(|(title, text)| crate::ai::ExtractedClause {
                clause_type: "other".into(), title: title.to_string(), text: text.to_string(), section_reference: None, importance: "low".into(),
            }).collect();
            let ext = extractions::insert(&conn, &extractions::CreateExtraction {
                document_id: doc.clone(), ai_provider: "fake".into(), ai_model: None, contract_type: "lease".into(),
                extracted_data: serde_json::to_string(&e).unwrap(), confidence_score: None, processing_time_ms: None,
            }).unwrap();
            risk_assessments::insert(&conn, &risk_assessments::CreateRiskAssessment {
                document_id: doc.clone(), extraction_id: ext.id, overall_score: 33, risk_level: "low".into(), flags: "[]".into(),
                left_out_flags: None, unconfirmed_clauses: left_out_of_score.unwrap_or(0), summary: Some("2 of 4 clauses are not confirmed: Moon.\n\nThe model's own words.".into()), ai_provider: "fake".into(),
            }).unwrap();
            if left_out_of_score.is_none() {
                conn.execute("UPDATE risk_assessments SET unconfirmed_clauses = NULL", []).unwrap();
            }
        }
        compose_report(&db, Arc::new(Titles), &doc).await.unwrap()
    }

    #[tokio::test]
    async fn the_report_prints_pages_for_confirmed_quotes_and_marks_the_others() {
        let quotes = [
            ("Rent", "Rent is due on the first day of each month."),
            ("Pets", "pets are allowed"),
            ("Moon", "The Tenant shall insure the moon."),
            ("Terms", "Net 30"),
        ];
        let report = report_with(&quotes, Some(2)).await;
        assert!(report.contains("Quotes confirmed in the contract: 2 of 4."), "{report}");
        assert!(report.contains("Quote: In the contract, pages 1-2\n  Text: Rent is due on the first day of each month.\n  Words just after it in the contract: \". No pets are allowed.\"\n"), "{report}");
        assert!(report.contains("Quote: In the contract, page 2\n  Words just before it in the contract: \"Rent is due on the first day of each month. No\"\n  Text: pets are allowed\n"), "{report}");
        assert_eq!(report.matches("Quote: Not confirmed.").count(), 1, "{report}");
        assert_eq!(report.matches("Quote: Not checked: too short to confirm.").count(), 1, "{report}");
        assert!(report.contains("The model did not see 2 of 4 clauses when it gave this score"), "{report}");
        assert!(report.contains("Told: The model's own words. Shown: Rent, Pets."), "the summary is written without the invented clause: {report}");
        assert!(report.contains("The summary leaves out 2 clause(s)"), "{report}");
    }

    #[tokio::test]
    async fn with_no_quote_confirmed_no_summary_is_written() {
        let report = report_with(&[("Moon", "The Tenant shall insure the moon.")], None).await;
        assert!(report.contains("No summary was written"), "{report}");
        assert!(!report.contains("Shown:"));
        assert!(report.contains("This score was made before quotes were checked") && report.contains("The summary leaves out 1"), "{report}");
        let clean = report_with(&[("Pets", "No pets are allowed.")], Some(0)).await;
        assert!(!clean.contains("Not confirmed") && !clean.contains("before quotes were checked"), "{clean}");
        assert!(!clean.contains("has changed since"), "{clean}");
        // The score counted a clause that is not confirmed today.
        let old = report_with(&[("Pets", "No pets are allowed."), ("Moon", "The Tenant shall insure the moon.")], Some(0)).await;
        assert!(old.contains("has changed since this score was made. Today 1 clause(s) are not confirmed"), "{old}");
    }
}
