use tauri::State;

use crate::analysis::compare;
use crate::db::{comparisons, Database};
use crate::error::AppResult;

#[tauri::command]
pub async fn compare_documents(
    db: State<'_, Database>,
    document_a_id: String,
    document_b_id: String,
) -> AppResult<comparisons::Comparison> {
    compare::compare_documents(&db, &document_a_id, &document_b_id).await
}
