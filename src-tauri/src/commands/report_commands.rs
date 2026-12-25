use std::sync::Arc;
use tauri::{Manager, State};

use crate::ai::{AiProvider, OllamaProvider, ClaudeProvider, OpenAiProvider};
use crate::analysis;
use crate::db::Database;
use crate::db::{reports, settings};
use crate::error::{AppError, AppResult};

fn create_provider(db: &Database) -> AppResult<Arc<dyn AiProvider>> {
    let conn = db.conn.lock().expect("db lock poisoned");
    let provider_name = settings::get(&conn, "ai_provider")?
        .unwrap_or_else(|| "ollama".to_string());

    match provider_name.as_str() {
        "ollama" => {
            let url = settings::get(&conn, "ollama_url")?
                .unwrap_or_else(|| "http://localhost:11434".to_string());
            let model = settings::get(&conn, "ollama_model")?
                .unwrap_or_else(|| "llama3".to_string());
            Ok(Arc::new(OllamaProvider::new(url, model)))
        }
        "claude" => {
            let api_key = settings::get(&conn, "claude_api_key")?
                .ok_or_else(|| AppError::Validation("Claude API key not configured".to_string()))?;
            let model = settings::get(&conn, "claude_model")?;
            Ok(Arc::new(ClaudeProvider::new(api_key, model)))
        }
        "openai" => {
            let api_key = settings::get(&conn, "openai_api_key")?
                .ok_or_else(|| AppError::Validation("OpenAI API key not configured".to_string()))?;
            let model = settings::get(&conn, "openai_model")?;
            Ok(Arc::new(OpenAiProvider::new(api_key, model)))
        }
        other => Err(AppError::Validation(format!("Unknown AI provider: {other}"))),
    }
}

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
