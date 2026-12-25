//! Comparing two stored contracts: every word, in order, without a model.

use serde_json::json;

use crate::ai::page_ranges;
use crate::analysis::reading::{ReadPage, THIN_LETTERS};
use crate::db::{comparisons, documents, pages, Database};
use crate::diff::{self, Line, Op, Read};
use crate::documents::{compute_file_hash, pdf};
use crate::error::{AppError, AppResult};
use crate::quote_match::PageText;

/// Not "No differences": nobody can tell whether a picture holds words.
const SAME: &str = "No differences in the text that could be read. Every word of it is the same, in the same order.";

/// What the text of a contract may be missing, so that its silence proves nothing. The letters are
/// those that were compared, so a scan under a printed header counts as a page without text.
/// `unseen` is what the PDF shows besides its text, or `None` when that is not known.
fn unread(name: &str, pages: &[ReadPage], read: &Read, unseen: Option<&pdf::Unseen>) -> Vec<String> {
    if pages.iter().any(|p| p.number == 0) {
        return vec![format!(
            "{name}: the pages are not stored, only the text. Headers and page numbers in it count as words, and a page without text would not be noticed."
        )];
    }
    let with = |test: fn(usize) -> bool| -> Vec<i32> { pages.iter().zip(&read.letters).filter(|(_, n)| test(**n)).map(|(p, _)| p.number as i32).collect() };
    let mut notes: Vec<String> = [(with(|n| n == 0), "no text"), (with(|n| n > 0 && n < THIN_LETTERS), "very little text")]
        .into_iter()
        .filter(|(pages, _)| !pages.is_empty())
        .map(|(pages, what)| format!("{name}: {what} on page {}. It may be a scan, and changes in a scan cannot be seen here.", page_ranges(&pages)))
        .collect();
    match unseen {
        None => notes.push(format!(
            "{name}: the stored PDF could not be looked at again. Form fields, stamps, comments or letters that are not in its text would not be noticed."
        )),
        Some(unseen) => {
            if !unseen.on_top.is_empty() {
                notes.push(format!("{name}: form fields, stamps, signatures or comments on page {}. What they say is not compared.", page_ranges(&unseen.on_top)));
            }
            if !unseen.unchecked.is_empty() {
                notes.push(format!("{name}: page {} could not be checked for form fields, stamps, signatures or comments.", page_ranges(&unseen.unchecked)));
            }
            if !unseen.nameless.is_empty() {
                notes.push(format!("{name}: page {} is not fully readable. The PDF does not say for sure which letters some signs are, so a change in them may not be seen. They may also be spaces only.", page_ranges(&unseen.nameless)));
            }
        }
    }
    notes
}

/// Look at the stored PDF again for what is not in its text. `None` when it is gone, is another file
/// than the one that was uploaded, or cannot be read. One without stored pages is not read again: that
/// was just tried, and the notes say so.
async fn look_for_unseen(db: &Database, id: &str) -> AppResult<Option<pdf::Unseen>> {
    if pages::list(&db.conn.lock().expect("db lock poisoned"), id)?.is_empty() {
        return Ok(None);
    }
    let doc = documents::get_by_id(&db.conn.lock().expect("db lock poisoned"), id)?;
    let path = std::path::PathBuf::from(&doc.stored_path);
    let file = path.clone();
    let hash = tauri::async_runtime::spawn_blocking(move || compute_file_hash(&file)).await;
    if !hash.is_ok_and(|hash| hash.is_ok_and(|hash| hash == doc.file_hash)) {
        return Ok(None);
    }
    Ok(pdf::read_blocking(path).await.ok().filter(|read| !read.pages.is_empty()).map(|read| read.unseen))
}

/// A list of words. A long one starts with how many there are.
fn counted(words: &[&str]) -> String {
    let count = if words.len() > 10 { format!("{} words: ", words.len()) } else { String::new() };
    format!("{count}{}", words.join(", "))
}

/// What was left out of a contract, line by line with the number of its pages.
fn left_out(name: &str, read: &Read) -> String {
    let line = |((line, ahead), on): &(Line, Vec<usize>)| {
        let counts = ahead.map(|n| format!(", # is {} to {}", on[0] as i64 + n, on[on.len() - 1] as i64 + n)).unwrap_or_default();
        let side = diff::only_side(on).map(|side| [", only odd ones", ", only even ones"][side]).unwrap_or_default();
        let missing: Vec<i32> = diff::missing(on, read.letters.len()).iter().map(|p| *p as i32 + 1).collect();
        let lacks = if missing.is_empty() { String::new() } else { format!(", not on {}", page_ranges(&missing)) };
        format!("\"{line}\" ({} of {} pages{side}{lacks}{counts})", on.len(), read.letters.len())
    };
    let lines: Vec<String> = read.left_out.iter().map(line).collect();
    format!("{name}: {}.", if lines.is_empty() { "nothing".to_string() } else { lines.join(", ") })
}

pub async fn compare_documents(db: &Database, a_id: &str, b_id: &str) -> AppResult<comparisons::Comparison> {
    if a_id == b_id {
        return Err(AppError::Validation("Choose two different documents".to_string()));
    }
    super::backfill_pages(db, a_id).await;
    super::backfill_pages(db, b_id).await;
    let (unseen_a, unseen_b) = (look_for_unseen(db, a_id).await?, look_for_unseen(db, b_id).await?);
    let conn = db.conn.lock().expect("db lock poisoned");
    let load = |id: &str| -> AppResult<(String, Vec<ReadPage>)> {
        Ok((documents::get_by_id(&conn, id)?.filename, super::pages_to_read(&conn, id)?.0))
    };
    let ((name_a, pages_a), (name_b, pages_b)) = (load(a_id)?, load(b_id)?);
    // Both files may have the same name, so the notes say which contract they mean.
    let (name_a, name_b) = (format!("First contract, {name_a}"), format!("Second contract, {name_b}"));
    fn view(pages: &[ReadPage]) -> Vec<PageText<'_>> {
        pages.iter().map(|p| PageText { page: p.number, text: &p.text }).collect()
    }
    let result = diff::compare(&view(&pages_a), &view(&pages_b));
    let mut notes = [unread(&name_a, &pages_a, &result.a, unseen_a.as_ref()), unread(&name_b, &pages_b, &result.b, unseen_b.as_ref())].concat();
    let partial = !notes.is_empty();
    if result.coarse {
        notes.push("Some passages are too different to compare word by word. Each of them is shown as one change.".to_string());
    }
    let no_broken_word = result.broken.is_empty();
    if !no_broken_word {
        let words = |ordinary: bool| counted(&result.broken.iter().filter(|(o, _)| *o == ordinary).map(|(_, word)| word.as_str()).collect::<Vec<_>>());
        for (words, what) in [(words(false), "Look at these words, the hyphen may belong to them"), (words(true), "Probably only broken to fit the line")] {
            if !words.is_empty() {
                notes.push(format!("{what}: {words}. The contracts write them differently: whole, broken at a line end, or with a hidden hyphen. They count as the same."));
            }
        }
    }
    let nothing_left_out = result.a.left_out.is_empty() && result.b.left_out.is_empty();
    if !nothing_left_out {
        notes.push(format!(
            "Left out at the edges of the pages, where # stands for a number that counts the pages.{} {} {}",
            if result.edges_differ { " They differ between the contracts in their words, pages or order." } else { "" },
            left_out(&name_a, &result.a),
            left_out(&name_b, &result.b)
        ));
    }

    let mut summary = match result.changes.len() {
        0 if partial => "No differences in the text that could be read.".to_string(),
        0 if !(nothing_left_out && no_broken_word) => "No differences in the text that was compared. The notes say what was left out.".to_string(),
        0 => SAME.to_string(),
        1 => "1 change found.".to_string(),
        n => format!("{n} changes found."),
    };
    if result.edges_differ {
        summary.push_str(" Lines left out at the page edges also differ. See the notes.");
    }
    if partial {
        summary.push_str(" Part of the text may be missing, so there may be more. See the notes.");
    }
    let changes: Vec<serde_json::Value> = result
        .changes
        .iter()
        .map(|c| {
            let op = |op: &Op| match op {
                Op::Same => "same",
                Op::Removed => "removed",
                Op::Added => "added",
            };
            let parts: Vec<_> = c.parts.iter().map(|(o, text)| json!({ "op": op(o), "text": text })).collect();
            json!({ "parts": parts, "page_a": c.page_a, "page_b": c.page_b, "moved": c.moved })
        })
        .collect();
    comparisons::insert(
        &conn,
        &comparisons::CreateComparison {
            document_a_id: a_id,
            document_b_id: Some(b_id),
            template_id: None,
            comparison_type: "exact_words",
            differences: &json!({ "changes": changes, "notes": notes }).to_string(),
            summary: Some(&summary),
            ai_provider: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::ingest;

    fn contract(line: &str) -> Vec<Vec<String>> {
        let rest = "1.2 The Landlord shall keep the roof, the pipes and the heating in good repair.";
        vec![vec![line.to_string(), rest.to_string()], vec!["2.1 Notices are sent in writing to the address on the first page.".to_string()]]
    }

    async fn compared(db: &Database, a: &str, b: &str) -> (String, serde_json::Value) {
        let c = compare_documents(db, a, b).await.unwrap();
        assert_eq!(c.ai_provider, None);
        (c.summary.unwrap(), serde_json::from_str(&c.differences).unwrap())
    }

    #[tokio::test]
    async fn two_stored_contracts_are_compared_without_any_provider() {
        let db = Database::in_memory().unwrap();
        let a = ingest(&db, "a", &contract("1.1 The Tenant shall not sublease the premises."), "lease");
        let b = ingest(&db, "b", &contract("1.1 The Tenant shall sublease the premises."), "lease");
        let (summary, result) = compared(&db, &a, &b).await;
        assert_eq!(summary, "1 change found.");
        let change = &result["changes"][0];
        assert_eq!(change["parts"][1], json!({ "op": "removed", "text": "not" }));
        assert_eq!(change["page_a"], json!(1));
        assert_eq!(result["notes"], json!([]));

        let copy = ingest(&db, "copy", &contract("1.1 The Tenant shall not sublease the premises."), "lease");
        assert_eq!(compared(&db, &a, &copy).await.0, SAME);
        assert!(compare_documents(&db, &a, &a).await.is_err());
    }

    /// Two leases with the same words and another rent in a form field, or in letters without a name.
    #[tokio::test]
    async fn what_the_pdf_shows_and_the_text_does_not_hold_is_never_called_the_same() {
        use crate::testsupport::{ingest_pdf, pdfgen::{build_pdf_edited, put_on_top, write_in_font, write_nameless}};
        let db = Database::in_memory().unwrap();
        let lines = contract("1.1 The rent is written below.");
        let with_field = |rent: &str| build_pdf_edited(&lines, |objects| put_on_top(objects, 0, &format!("/Subtype /Widget /FT /Tx /T (rent) /V ({rent})")));
        let a = ingest_pdf(&db, "a", &with_field("1,450"), "lease");
        let b = ingest_pdf(&db, "b", &with_field("9,450"), "lease");
        let c = ingest_pdf(&db, "c", &build_pdf_edited(&lines, |objects| write_nameless(objects, 1)), "lease");
        let (summary, result) = compared(&db, &a, &b).await;
        assert_eq!(summary, "No differences in the text that could be read. Part of the text may be missing, so there may be more. See the notes.");
        // Both files are called contract.pdf.
        assert_eq!(result["notes"], json!([
            "First contract, contract.pdf: form fields, stamps, signatures or comments on page 1. What they say is not compared.",
            "Second contract, contract.pdf: form fields, stamps, signatures or comments on page 1. What they say is not compared."
        ]));
        let (summary, result) = compared(&db, &c, &a).await;
        assert!(summary.contains("Part of the text may be missing"), "{summary}");
        assert!(result["notes"][0].as_str().unwrap().contains("page 2 is not fully readable"), "{result}");
        // Two rents in a font that numbers its letters as they come: both read "AB".
        let numbered = "<< /Type /Font /Subtype /Type1 /BaseFont /Odd /FirstChar 65 /LastChar 66 /Widths [500 500] /Encoding << /Differences [65 /g1 /g2] >> >>";
        let rent = |tag: &str| ingest_pdf(&db, tag, &build_pdf_edited(&lines, |objects| write_in_font(objects, 0, numbered, "(AB) Tj")), "lease");
        let (summary, result) = compared(&db, &rent("d"), &rent("e")).await;
        assert!(summary.contains("Part of the text may be missing"), "{summary}");
        assert!(result["notes"][1].as_str().unwrap().contains("Second contract, contract.pdf: page 1 is not fully readable"), "{result}");
        // Another file in the place of the one that was uploaded says nothing about it.
        let stored: String = db.conn.lock().unwrap().query_row("SELECT stored_path FROM documents WHERE id = ?1", [&b], |r| r.get(0)).unwrap();
        std::fs::write(stored, build_pdf_edited(&lines, |_| {})).unwrap();
        let (_, result) = compared(&db, &b, &c).await;
        assert!(result["notes"][0].as_str().unwrap().contains("First contract, contract.pdf: the stored PDF could not be looked at again"), "{result}");
        // Without the file nobody can tell.
        db.conn.lock().unwrap().execute("UPDATE documents SET stored_path = '' WHERE id = ?1", [&a]).unwrap();
        let (_, result) = compared(&db, &a, &b).await;
        assert!(result["notes"][0].as_str().unwrap().contains("could not be looked at again"), "{result}");
    }

    #[test]
    fn a_long_list_of_words_starts_with_their_number_and_keeps_them_all() {
        let words: Vec<String> = (0..214).map(|n| format!("re-{n}")).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!((counted(&[]), counted(&words[..2])), (String::new(), "re-0, re-1".to_string()));
        let long = counted(&words);
        assert!(long.starts_with("214 words: re-0, re-1, ") && long.ends_with(", re-213") && long.matches("re-").count() == 214, "{long}");
    }

    /// "Every word is the same" stands only when nothing at all was left out.
    #[tokio::test]
    async fn what_was_left_out_is_named_also_when_it_matches() {
        let db = Database::in_memory().unwrap();
        let with_header = |header: &str| {
            let mut lines = contract("1.1 The Tenant shall not sublease the premises.");
            lines.iter_mut().for_each(|page| page.insert(0, header.to_string()));
            lines
        };
        let a = ingest(&db, "a", &with_header("Lease, rent $1,450.00"), "lease");
        let b = ingest(&db, "b", &with_header("Lease, rent $1,450.00"), "lease");
        let c = ingest(&db, "c", &with_header("Lease, rent $9,450.00"), "lease");
        let (summary, result) = compared(&db, &a, &b).await;
        assert_eq!(summary, "No differences in the text that was compared. The notes say what was left out.");
        let note = result["notes"][0].as_str().unwrap().to_string();
        assert!(note.contains("\"Lease, rent $1,450.00\" (2 of 2 pages)") && !note.contains("differ"), "{note}");
        let (summary, result) = compared(&db, &a, &c).await;
        assert!(summary.ends_with("Lines left out at the page edges also differ. See the notes."), "{summary}");
        let note = result["notes"][0].as_str().unwrap();
        assert!(note.contains("They differ") && note.contains("$9,450.00"), "{note}");
    }

    /// A page that may be a scan, or text without pages: never a plain "No differences".
    #[tokio::test]
    async fn a_contract_that_may_not_be_whole_is_never_called_the_same() {
        let db = Database::in_memory().unwrap();
        let mut lines = contract("1.1 The Tenant shall not sublease the premises.");
        // Pages 3 and 4 are scans, one of them with a stamp. Every page has a printed header.
        lines.extend([vec![], vec!["Exhibit A".to_string()]]);
        lines.iter_mut().for_each(|page| page.insert(0, "Lease of the house at Harbor Lane, second draft".to_string()));
        let a = ingest(&db, "a", &lines, "lease");
        let b = ingest(&db, "b", &lines, "lease");
        let (summary, result) = compared(&db, &a, &b).await;
        assert!(summary.starts_with("No differences in the text that could be read. Part of the text may be missing"), "{summary}");
        let notes = result["notes"].to_string();
        assert!(notes.contains("no text on page 3.") && notes.contains("very little text on page 4."), "{notes}");
        assert!(notes.contains("second draft\\\" (4 of 4 pages)"), "what was left out is named: {notes}");

        {
            let conn = db.conn.lock().unwrap();
            conn.execute("DELETE FROM document_pages WHERE document_id = ?1", [&b]).unwrap();
            conn.execute("UPDATE documents SET stored_path = '' WHERE id = ?1", [&b]).unwrap();
        }
        let (summary, result) = compared(&db, &b, &a).await;
        assert!(summary.contains("there may be more"), "{summary}");
        assert!(result["notes"][0].as_str().unwrap().contains("the pages are not stored"));
    }
}
