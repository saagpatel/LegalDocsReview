mod error;
mod db;
mod ai;
mod documents;
mod diff;
mod quote_match;
mod analysis;
mod commands;
mod navigation;
mod private_file;
#[cfg(test)]
mod testsupport;

pub use documents::pdf::helper::read_pdf_if_asked;
use tauri::Manager;

use db::Database;

use commands::document_commands::*;
use commands::settings_commands::*;
use commands::analysis_commands::*;
use commands::comparison_commands::*;
use commands::template_commands::*;
use commands::report_commands::*;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(navigation::guard())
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

            if let Some(in_use) = documents::store::start(&database, &app_data, &app_data.join("documents")) {
                app.manage(in_use);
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
            list_documents,
            delete_document,
            get_document_stats,
            // Settings
            get_setting,
            set_setting,
            // Analysis
            analyze_document,
            get_extractions,
            get_risk_assessments,
            get_clause_checks,
            // Comparison
            compare_documents,
            // Templates
            create_template,
            list_templates,
            delete_template,
            // Reports
            generate_report,
            get_reports,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
