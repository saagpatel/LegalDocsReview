use tauri::State;

use crate::ai::create_provider;
use crate::analysis;
use crate::db::Database;
use crate::db::comparisons;
use crate::error::AppResult;

#[tauri::command]
pub async fn compare_documents(
    db: State<'_, Database>,
    document_a_id: String,
    document_b_id: String,
) -> AppResult<comparisons::Comparison> {
    // The changes come from an exact word comparison. A provider only explains them, and the
    // comparison works the same without one.
    let provider = create_provider(&db).ok();
    analysis::compare::compare(&db, &document_a_id, &document_b_id, provider).await
}
