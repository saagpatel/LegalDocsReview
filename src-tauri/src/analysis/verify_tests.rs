//! Quotes against the contract, at the level of the finished analysis and the exported report.

use super::*;
use crate::ai::ExtractedClause;
use crate::analysis::reading::ReadPage;
use crate::analysis::verify::check_clauses;
use crate::db::Database;
use crate::testsupport::synth;

fn mutations(text: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(pos) = text.find(|c: char| c.is_ascii_digit()) {
        let mut s = text.to_string();
        let d = s.as_bytes()[pos];
        let nd = if d == b'9' { b'1' } else { d + 1 };
        s.replace_range(pos..pos + 1, std::str::from_utf8(&[nd]).unwrap());
        out.push(("a changed number", s));
    }
    if text.contains(" shall not ") {
        out.push(("a dropped not", text.replacen(" shall not ", " shall ", 1)));
    } else if text.contains(" shall ") {
        out.push(("shall became may", text.replacen(" shall ", " may ", 1)));
    } else if text.contains(" may ") {
        out.push(("may became must", text.replacen(" may ", " must ", 1)));
    }
    out.push(("an invented sentence", "The Tenant shall keep exactly seven goldfish in the lobby at all times of year.".to_string()));
    out
}

fn page_rows(db: &Database, id: &str) -> Vec<ReadPage> {
    let conn = db.conn.lock().unwrap();
    pages::list(&conn, id)
        .unwrap()
        .into_iter()
        .map(|p| ReadPage { number: p.page_number as u32, text: p.text })
        .collect()
}

/// Ten synthetic contracts, laid out and passed through the real PDF reader. Every true quote
/// (and noisy copies of it) must be found; every planted fake must stay grey.
#[test]
fn ten_contracts_true_quotes_green_and_planted_fakes_grey() {
    let db = Database::in_memory().unwrap();
    let (mut total, mut grey, mut fakes, mut green_fakes) = (0, 0, 0, Vec::new());
    for (ci, c) in synth::ten().iter().enumerate() {
        let lines = synth::layout(c, 46 + ci * 3, 30);
        let id = crate::testsupport::ingest(&db, &format!("ten{ci}"), &lines, c.kind);
        let pages = page_rows(&db, &id);
        assert!(pages.len() >= 2, "contract {ci} should run over a page break");
        for (ty, text) in &c.clauses {
            let noisy = [
                text.clone(),
                text.replace('\'', "\u{2019}"),
                text.trim_end_matches('.').to_string(),
                text.replace(' ', "  "),
            ];
            for q in noisy {
                total += 1;
                let clause = ExtractedClause { clause_type: ty.clone(), title: ty.clone(), text: q.clone(), section_reference: None, importance: "high".into() };
                if !check_clauses(&pages, &[clause])[0].confirmed {
                    grey += 1;
                    eprintln!("grey true quote, contract {ci}, {ty}: {q}");
                }
            }
            for (what, fake) in mutations(text) {
                fakes += 1;
                let clause = ExtractedClause { clause_type: ty.clone(), title: ty.clone(), text: fake.clone(), section_reference: None, importance: "high".into() };
                if check_clauses(&pages, &[clause])[0].confirmed {
                    green_fakes.push(format!("contract {ci} {ty}: {what}"));
                }
            }
        }
    }
    eprintln!("true quotes: {total}, grey: {grey}; planted fakes: {fakes}, wrongly green: {}", green_fakes.len());
    assert!(green_fakes.is_empty(), "{green_fakes:?}");
    assert!(grey * 5 <= total, "more than 20 percent of true quotes stayed grey: {grey} of {total}");
    assert_eq!(grey, 0);
}

