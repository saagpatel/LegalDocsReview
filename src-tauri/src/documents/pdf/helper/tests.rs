//! Every file here is made by the tests. Files that end their reader are only ever read in a child.
use super::*;

/// Arguments that make the test runner run one test of this file and nothing else.
pub(super) fn only(test: &str) -> [String; 5] {
    let name = format!("documents::pdf::helper::tests::{test}");
    [name, "--exact".into(), "--ignored".into(), "--nocapture".into(), "--".into()]
}

/// The helpers this process started, by what they read.
static STARTED: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());

pub(super) fn note_start(path: &Path, pid: u32) {
    STARTED.lock().unwrap().push((path.into(), pid));
}

#[test]
#[ignore = "not a test: the helper process of the other tests"]
fn the_helper_itself() {
    if std::env::args_os().any(|arg| arg == ARG) {
        serve();
    }
}

#[test]
#[ignore = "not a test: an app that another test kills while it reads"]
fn an_app_that_reads() {
    if let Some(path) = std::env::args_os().skip_while(|arg| arg != "--").nth(1) {
        let _ = read(Path::new(&path), &AtomicBool::new(false));
    }
}

#[cfg(unix)]
mod on_unix {
    use super::*;
    use crate::db::pages::{ensure, ensure_with, NoPages};
    use crate::db::{documents, Database};
    use crate::testsupport::contracts::lease_lines;
    use crate::testsupport::pdfgen::{build_pdf, build_pdf_locked, build_pdf_with};
    use std::fs;
    use tauri::async_runtime::block_on;
    use tempfile::TempDir;

    const REMEMBERED: &str = "PDF extraction error: This PDF can't be read safely";
    const MAY_PASS: &str = "IO error: This PDF can't be read safely";
    const DEEP: usize = 100_000;

    fn read_now(path: &Path) -> AppResult<PdfExtractionResult> {
        read(path, &AtomicBool::new(false))
    }

    fn run_now(command: Command, limits: Limits) -> Result<Answer, Stop> {
        run(command, Path::new("a.pdf"), &limits, &AtomicBool::new(false))
    }

    fn file(name: &str, bytes: &[u8]) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    /// A path whose reading never ends: a named pipe nobody writes to.
    fn endless() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("endless.pdf");
        assert!(Command::new("mkfifo").arg(&path).status().unwrap().success());
        (dir, path)
    }

    /// A stand-in for the helper: a shell script, with `text` as its first argument.
    fn script(script: &str, text: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sh", text]);
        command
    }

    fn within_a_minute<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            if let Some(found) = look() {
                return found;
            }
            thread::sleep(TICK);
        }
        panic!("waited too long for: {what}");
    }

    /// The helper this process started to read `path`.
    fn helper_of(path: &Path) -> i32 {
        within_a_minute("the helper to start", || {
            let started = STARTED.lock().unwrap();
            started.iter().find(|(p, _)| p == path).map(|(_, pid)| *pid as i32)
        })
    }

    /// Gone and reaped: a process that ended but was not reaped still has its number.
    fn is_gone(pid: i32) -> bool {
        unsafe { system::kill(pid, 0) != 0 }
    }

    fn wait_until_gone(pid: i32) {
        within_a_minute("the helper to end", || is_gone(pid).then_some(()));
    }

    fn nested(open: &str, close: &str) -> String {
        format!("{}1{}", open.repeat(DEEP), close.repeat(DEEP))
    }

    fn in_an_object_stream(object: String) -> String {
        let body = format!("9 0 {object}");
        format!("<< /Type /ObjStm /N 1 /First 4 /Length {} >>\nstream\n{body}\nendstream", body.len())
    }

    #[test]
    fn a_file_that_ends_its_reader_does_not_end_the_app() {
        let arrays = nested("[", "]");
        let dictionaries = nested("<</A ", ">>");
        for object in
            [in_an_object_stream(arrays.clone()), in_an_object_stream(dictionaries.clone()), arrays, dictionaries]
        {
            let (_dir, path) = file("deep.pdf", &build_pdf_with(&lease_lines(1, &[]), object));
            // Read directly, it really ends a process, and for this reason.
            let stop = run(command().unwrap(), &path, &LIMITS, &AtomicBool::new(false));
            assert!(matches!(stop, Err(Stop::Overflowed)), "{stop:?}");
            assert_eq!(read_now(&path).unwrap_err().to_string(), REMEMBERED);
        }
    }

    #[test]
    fn the_helper_gives_exactly_what_direct_reading_gives() {
        let many = build_pdf(&lease_lines(120, &[]));
        let cut = many[..many.len() / 2].to_vec();
        let files = [
            ("normal", build_pdf(&lease_lines(3, &[]))),
            ("many pages", many),
            ("a blank page", build_pdf(&[lease_lines(1, &[]).remove(0), vec![]])),
            ("locked", build_pdf_locked(&lease_lines(2, &[]))),
            ("no text", build_pdf(&[vec![], vec![]])),
            ("damaged", cut),
            ("not a PDF", b"hello".to_vec()),
            ("empty", Vec::new()),
        ];
        let mut words = Vec::new();
        for (name, bytes) in files {
            let (_dir, path) = file("contract.pdf", &bytes);
            match (read_now(&path), read_in_this_process(&path)) {
                (Ok(helper), Ok(direct)) => {
                    assert_eq!(helper, direct, "{name}");
                    if name == "many pages" {
                        assert!(direct.text.len() > 200_000, "more than a pipe holds");
                        assert_eq!(direct.page_count, Some(120));
                    }
                }
                (Err(helper), Err(direct)) => {
                    assert_eq!(format!("{helper:?}"), format!("{direct:?}"), "{name}");
                    words.push(helper.to_string());
                }
                (helper, direct) => panic!("{name}: {helper:?} but directly {direct:?}"),
            }
        }
        assert_eq!(words.len(), 5, "{words:?}");
        assert!(words[0].contains("password"), "{words:?}");
        assert!(words[1].contains("no extractable text"), "{words:?}");

        for path in ["/nonexistent/file.pdf", "/"] {
            let path = Path::new(path);
            let (helper, direct) = (read_now(path).unwrap_err(), read_in_this_process(path).unwrap_err());
            assert_eq!(format!("{helper:?}"), format!("{direct:?}"));
        }
    }

    #[test]
    fn any_file_name_works() {
        let pdf = build_pdf(&lease_lines(1, &[]));
        for name in ["two words.pdf", "-dash.pdf", "--exact", "it's \"é\" 契約.pdf"] {
            let (_dir, path) = file(name, &pdf);
            assert_eq!(read_now(&path).unwrap().page_count, Some(1), "{name}");
        }
        // The dash first in the whole path. The name exists nowhere, so the file is missed.
        let missing = read_now(Path::new("-no-such-file.pdf")).unwrap_err();
        assert!(matches!(missing, AppError::Io(e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn a_helper_that_takes_too_long_is_ended_with_all_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("pid");
        let family = script("/bin/sleep 600 & echo $! > \"$1\"; wait", note.to_str().unwrap());
        let short = Limits { time: Duration::from_secs(1), ..LIMITS };
        assert!(matches!(run_now(family, short), Err(Stop::TooSlow)));
        wait_until_gone(fs::read_to_string(note).unwrap().trim().parse().unwrap());
    }

    #[test]
    fn a_helper_that_grows_too_big_is_ended() {
        // Two bytes of the file become one object of about a hundred bytes in memory.
        let numbers = format!("[{}]", "0 ".repeat(1_000_000));
        let (_dir, path) = file("big.pdf", &build_pdf_with(&lease_lines(1, &[]), numbers));
        let small = Limits { memory: 60 * 1024 * 1024, ..LIMITS };
        let stop = run(command().unwrap(), &path, &small, &AtomicBool::new(false)).unwrap_err();
        assert!(matches!(stop, Stop::TooMuchMemory), "{stop:?}");
        // It was the limit: with the real one the same file is read.
        assert_eq!(read_now(&path).unwrap().page_count, Some(1));
    }

    /// A document of an older build: it has text but no pages, and its stored file holds `pdf`.
    fn old_document(db: &Database, pdf: &[u8]) -> String {
        let id = crate::testsupport::ingest(db, "old", &lease_lines(1, &[]), "lease");
        let conn = db.conn.lock().unwrap();
        let path = documents::get_by_id(&conn, &id).unwrap().stored_path;
        fs::write(&path, pdf).unwrap();
        let hash = crate::documents::compute_file_hash(Path::new(&path)).unwrap();
        conn.execute("UPDATE documents SET file_hash = ?1", [hash]).unwrap();
        conn.execute("DELETE FROM document_pages", []).unwrap();
        id
    }

    fn remembered(db: &Database) -> i64 {
        let conn = db.conn.lock().unwrap();
        conn.query_row("SELECT count(*) FROM page_backfill_failed", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn what_may_pass_is_not_remembered_and_the_next_opening_reads_the_pages() {
        let slow = Limits { time: Duration::from_millis(100), ..LIMITS };
        let big = Limits { memory: 1, ..LIMITS };
        for (limits, kill) in [(LIMITS, true), (slow, false), (big, false)] {
            let db = Database::in_memory().unwrap();
            let id = old_document(&db, &build_pdf(&lease_lines(2, &[])));
            let (_dir, path) = endless();
            let killer = kill.then(|| {
                let path = path.clone();
                thread::spawn(move || {
                    let pid = helper_of(&path);
                    unsafe { system::kill(pid, system::SIGKILL) };
                })
            });
            let first = ensure_with(&db, &id, |_| async {
                let failed = read_within(&limits, &path, &AtomicBool::new(false));
                assert_eq!(failed.as_ref().unwrap_err().to_string(), MAY_PASS);
                failed
            });
            assert_eq!(block_on(first).unwrap().missing, Some(NoPages::TryAgain));
            assert!(is_gone(helper_of(&path)));
            assert_eq!(remembered(&db), 0);
            assert_eq!(block_on(ensure(&db, &id)).unwrap().pages.len(), 2);
            if let Some(killer) = killer {
                killer.join().unwrap();
            }
        }
    }

    #[test]
    fn a_file_that_ends_its_reader_is_remembered_and_not_read_again() {
        let db = Database::in_memory().unwrap();
        let id = old_document(&db, &build_pdf_with(&lease_lines(1, &[]), nested("[", "]")));
        assert_eq!(block_on(ensure(&db, &id)).unwrap().missing, Some(NoPages::Unreadable));
        assert_eq!(remembered(&db), 1);
        let again = ensure_with(&db, &id, |_| async { panic!("read again") });
        assert_eq!(block_on(again).unwrap().missing, Some(NoPages::Unreadable));
    }

    #[test]
    fn a_second_reading_waits_its_turn_and_a_cancelled_one_ends() {
        let (_dir, path) = endless();
        let first = tauri::async_runtime::spawn(crate::documents::pdf::read_blocking(path.clone()));
        let pid = helper_of(&path);

        let (_dir, next) = file("next.pdf", &build_pdf(&lease_lines(2, &[])));
        let limits = Limits { time: Duration::from_secs(5), ..LIMITS };
        let second = thread::spawn({
            let next = next.clone();
            move || read_within(&limits, &next, &AtomicBool::new(false))
        });
        // Longer than its limit: the wait does not count.
        thread::sleep(Duration::from_secs(6));
        assert!(!STARTED.lock().unwrap().iter().any(|(p, _)| *p == next));
        assert!(!is_gone(pid));

        first.abort();
        assert_eq!(second.join().unwrap().unwrap(), read_in_this_process(&next).unwrap());
        assert!(is_gone(pid));
    }

    #[test]
    fn the_helper_ends_when_the_app_is_killed() {
        let (_dir, path) = endless();
        let mut app = Command::new(std::env::current_exe().unwrap())
            .args(only("an_app_that_reads"))
            .arg(&path)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let children = ["-f", "-l", "-P", &app.id().to_string(), &ARG[2..]];
        let found = within_a_minute("the helper to start", || {
            let found = Command::new("pgrep").args(children).output().unwrap();
            Some(String::from_utf8(found.stdout).unwrap()).filter(|line| !line.is_empty())
        });
        app.kill().unwrap();
        app.wait().unwrap();
        wait_until_gone(found.split_whitespace().next().unwrap().parse().unwrap());
    }

    #[test]
    fn only_a_whole_answer_counts() {
        let answer = Answer::Read(PdfExtractionResult {
            text: "% \u{0} é\n契約".into(),
            page_count: Some(1),
            pages: vec!["% \u{0} é\n契約".into()],
            unseen: Default::default(),
            file_hash: "ab12".into(),
        });
        let mark = std::str::from_utf8(MARK).unwrap();
        let json = serde_json::to_string(&answer).unwrap();
        let whole = format!("a line of a library{mark}{json}");
        let say = |text: &str| script("printf %s \"$1\" >&2", text);

        assert_eq!(run_now(say(&whole), LIMITS).unwrap(), answer);
        let half = &whole[..whole.len() - 3];
        for wrong in ["", "rubbish", json.as_str(), half, mark, &format!("{whole} more")] {
            assert!(matches!(run_now(say(wrong), LIMITS), Err(Stop::Died)), "{wrong}");
        }
        let short = Limits { answer: whole.len() as u64 - 1, ..LIMITS };
        assert!(matches!(run_now(say(&whole), short), Err(Stop::AnswerTooLong)));

        // What the tests were started with does not reach the helper.
        std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo");
        let bare = script("[ -z \"$CARGO_MANIFEST_DIR\" ] && printf %s \"$1\" >&2", &whole);
        assert_eq!(run_now(bare, LIMITS).unwrap(), answer);
    }

    #[test]
    fn a_program_that_cannot_start_is_not_the_fault_of_the_file() {
        let stop = run_now(Command::new("/nonexistent/program"), LIMITS).unwrap_err();
        assert!(matches!(stop, Stop::NotStarted(e) if e.kind() == io::ErrorKind::NotFound));
    }
}
