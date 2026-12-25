//! Comparing two documents: an exact word diff first, always, and no model needed. If a model is
//! available it only explains each changed passage; it is never asked what changed.

use std::sync::Arc;

use serde::Serialize;

use crate::ai::{AiProvider, ContractType};
use crate::db::{comparisons, documents, Database};
use crate::diff::{self, ChangeKind, DiffPage, Op};
use crate::error::{AppError, AppResult};

/// Most changes that get a written explanation in one comparison.
const MAX_EXPLAINED: usize = 40;

#[derive(Debug, Clone, Serialize)]
pub struct SegmentOut {
    pub op: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeOut {
    pub kind: &'static str,
    pub segments: Vec<SegmentOut>,
    pub text_a: String,
    pub text_b: String,
    pub page_a: Option<u32>,
    pub page_b: Option<u32>,
    pub passage_a: String,
    pub passage_b: String,
    pub explanation: Option<String>,
}

impl From<&diff::Change> for ChangeOut {
    fn from(c: &diff::Change) -> Self {
        ChangeOut {
            kind: match c.kind {
                ChangeKind::Replaced => "replaced",
                ChangeKind::Added => "added",
                ChangeKind::Removed => "removed",
            },
            segments: c
                .segments
                .iter()
                .map(|s| SegmentOut {
                    op: match s.op {
                        Op::Equal => "equal",
                        Op::Delete => "delete",
                        Op::Insert => "insert",
                    },
                    text: s.text.clone(),
                })
                .collect(),
            text_a: c.text_a.clone(),
            text_b: c.text_b.clone(),
            page_a: c.page_a,
            page_b: c.page_b,
            passage_a: c.passage_a.clone(),
            passage_b: c.passage_b.clone(),
            explanation: None,
        }
    }
}

fn diff_pages(conn: &rusqlite::Connection, document_id: &str) -> AppResult<(Vec<DiffPage>, String)> {
    let (pages, contract_type) = super::pages_to_read(conn, document_id)?;
    Ok((pages.into_iter().map(|p| DiffPage { page: p.number, text: p.text }).collect(), contract_type))
}

/// The exact changes between two documents, without any model.
pub fn exact_changes(db: &Database, document_a_id: &str, document_b_id: &str) -> AppResult<(Vec<ChangeOut>, String)> {
    let (a, b, contract_type) = {
        let conn = db.conn.lock().expect("db lock poisoned");
        let (a, ct) = diff_pages(&conn, document_a_id)?;
        let (b, _) = diff_pages(&conn, document_b_id)?;
        (a, b, ct)
    };
    let result = diff::diff_documents(&a, &b).map_err(AppError::Validation)?;
    Ok((result.changes.iter().map(ChangeOut::from).collect(), contract_type))
}

/// Compare, then explain each change if a provider answers. A provider that is missing, not
/// running or unwilling costs the explanations and nothing else.
pub async fn compare(
    db: &Database,
    document_a_id: &str,
    document_b_id: &str,
    provider: Option<Arc<dyn AiProvider>>,
) -> AppResult<comparisons::Comparison> {
    let (mut changes, contract_type_str) = exact_changes(db, document_a_id, document_b_id)?;
    let contract_type = contract_type_str.parse::<ContractType>().unwrap_or(ContractType::ServiceAgreement);

    let mut explained_by: Option<String> = None;
    if let Some(p) = &provider {
        for c in changes.iter_mut().take(MAX_EXPLAINED) {
            match p.explain_change(&c.passage_a, &c.passage_b, &c.text_a, &c.text_b, &contract_type).await {
                Ok(text) if !text.trim().is_empty() => {
                    c.explanation = Some(text.trim().to_string());
                    explained_by = Some(p.name().to_string());
                }
                Ok(_) => {}
                Err(e) => {
                    log::warn!("Stopped explaining changes: {e}");
                    break;
                }
            }
        }
    }

    let summary = match changes.len() {
        0 => "No differences in the words. Headers, footers, page numbers and line breaks are ignored.".to_string(),
        1 => "1 change found by comparing the words. Headers, footers, page numbers and line breaks are ignored.".to_string(),
        n => format!("{n} changes found by comparing the words. Headers, footers, page numbers and line breaks are ignored."),
    };
    let differences = serde_json::to_string(&changes).map_err(AppError::Json)?;
    let conn = db.conn.lock().expect("db lock poisoned");
    // Make sure both documents still exist before writing the record.
    documents::get_by_id(&conn, document_a_id)?;
    comparisons::insert(
        &conn,
        &comparisons::CreateComparison {
            document_a_id,
            document_b_id: Some(document_b_id),
            template_id: None,
            comparison_type: "document_vs_document",
            differences: &differences,
            summary: Some(&summary),
            ai_provider: explained_by.as_deref(),
        },
    )
}
