//! The real program, called the way the app calls it to read one PDF. Without the first line of
//! `main` every reading would start a second app, and no other test would notice.
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn it_reads_one_pdf_and_ends() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("not a.pdf");
    std::fs::write(&path, "hello").unwrap();
    // A home of its own: should this start the app after all, it stays away from real documents.
    let mut helper = Command::new(env!("CARGO_BIN_EXE_legal-docs-review"))
        .arg("--read-one-pdf-for-the-app")
        .env_clear()
        .env("HOME", folder.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let name = path.to_str().unwrap().as_bytes();
    let mut to_helper = helper.stdin.take().unwrap();
    to_helper.write_all(&(name.len() as u64).to_le_bytes()).unwrap();
    to_helper.write_all(name).unwrap();

    let started = Instant::now();
    while helper.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = helper.kill();
    let mut answer = String::new();
    helper.stderr.take().unwrap().read_to_string(&mut answer).unwrap();
    assert!(answer.contains(r#"{"Unreadable":"Failed to read the PDF"#), "{answer}");
    assert_eq!(helper.wait().unwrap().code(), Some(0));
}
