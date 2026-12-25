use tauri::State;

use crate::db::{baselines, Database};
use crate::error::AppResult;

#[tauri::command]
pub async fn mark_baseline(db: State<'_, Database>, document_id: String) -> AppResult<()> {
    let conn = db.conn.lock().expect("db lock poisoned");
    baselines::mark(&conn, &document_id)
}

#[tauri::command]
pub async fn unmark_baseline(db: State<'_, Database>, document_id: String) -> AppResult<()> {
    let conn = db.conn.lock().expect("db lock poisoned");
    baselines::unmark(&conn, &document_id)
}
