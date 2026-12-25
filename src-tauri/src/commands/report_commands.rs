use tauri::{Manager, State};

use crate::ai::create_provider;
use crate::analysis;
use crate::db::Database;
use crate::db::reports;
use crate::error::AppResult;

#[tauri::command]
pub async fn generate_report(
    db: State<'_, Database>,
    document_id: String,
    app_handle: tauri::AppHandle,
) -> AppResult<reports::Report> {
    let provider = create_provider(&db)?;
    let report_content = analysis::report::compose_report(&db, provider, &document_id).await?;

    // Save report
    let conn = db.conn.lock().expect("db lock poisoned");
    let report = reports::insert(&conn, &document_id, "full_analysis", &report_content, "text")?;

    // Also export as text file
    let app_data = app_handle.path().app_data_dir()
        .expect("failed to get app data dir");
    let reports_dir = app_data.join("reports");
    std::fs::create_dir_all(&reports_dir)?;
    let filename = format!("report_{}.txt", &report.id[..8]);
    let export_path = reports_dir.join(&filename);
    std::fs::write(&export_path, &report_content)?;

    Ok(report)
}

#[tauri::command]
pub async fn get_reports(
    db: State<'_, Database>,
    document_id: String,
) -> AppResult<Vec<reports::Report>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    reports::list_by_document(&conn, &document_id)
}
