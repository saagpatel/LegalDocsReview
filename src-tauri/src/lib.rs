mod error;
mod db;
mod ai;
mod documents;
mod diff;
mod quote_match;
mod analysis;
mod commands;
#[cfg(test)]
mod testsupport;
#[cfg(test)]
mod live_tests;

use tauri::Manager;

use db::Database;

use commands::document_commands::*;
use commands::settings_commands::*;
use commands::analysis_commands::*;
use commands::comparison_commands::*;
use commands::report_commands::*;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }

            let app_data = app.handle().path().app_data_dir()
                .expect("failed to get app data dir");
            std::fs::create_dir_all(&app_data)
                .expect("failed to create app data directory");

            let db_path = app_data.join("legal_docs_review.db");
            let database = Database::new(&db_path)
                .expect("failed to initialize database");

            // Templates from earlier versions become baseline documents, once.
            {
                let conn = database.conn.lock().expect("db lock poisoned");
                db::baselines::migrate_templates(&conn)
                    .expect("failed to move templates to baseline documents");
            }

            app.manage(database);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Documents
            upload_document,
            extract_document_text,
            get_document,
            get_document_pages,
            set_baseline,
            list_documents,
            delete_document,
            get_document_stats,
            // Settings
            get_setting,
            set_setting,
            // Analysis
            analyze_document,
            get_extractions,
            get_clause_review,
            get_risk_assessments,
            // Comparison
            compare_documents,
            // Reports
            generate_report,
            get_reports,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
