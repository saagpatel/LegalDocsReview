mod error;
mod db;
mod ai;
mod documents;
mod diff;
mod quote_match;
mod analysis;
mod commands;
mod navigation;
mod only_one;
mod private_file;
#[cfg(test)]
mod testsupport;

pub use documents::pdf::helper::read_pdf_if_asked;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

use commands::baseline_commands::*;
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
            let (in_use, database) = match only_one::open(&app_data) {
                Ok(opened) => opened,
                Err(refused) => {
                    let app = app.handle().clone();
                    app.dialog().message(refused.to_string()).title("LegalDocs").show(move |_| app.exit(1));
                    return Ok(());
                }
            };
            documents::store::finish_uploads(&database, &app_data.join("documents"));
            app.manage(in_use);
            app.manage(database);

            // Only now, so that a copy that does not start shows no window, and no page asks for data
            // before there is any.
            for window in &app.config().app.windows {
                tauri::WebviewWindowBuilder::from_config(app, window)?.build()?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Documents
            upload_document,
            extract_document_text,
            get_document,
            get_document_pages,
            list_documents,
            mark_baseline,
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
