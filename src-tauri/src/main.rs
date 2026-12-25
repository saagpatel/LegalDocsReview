// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
  // In the helper process this reads one PDF and does not come back.
  app_lib::read_pdf_if_asked();
  app_lib::run();
}
