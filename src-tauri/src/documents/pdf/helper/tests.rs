//! Every file here is made by the tests. Files that end their reader are only ever read in a child.
use super::*;

/// Arguments that make the test runner run one test of this file and nothing else.
pub(super) fn only(test: &str) -> [String; 5] {
    let name = format!("documents::pdf::helper::tests::{test}");
    [
        name,
        "--exact".into(),
        "--ignored".into(),
        "--nocapture".into(),
        "--".into(),
    ]
}

/// The path after `ARG`, when a test of this file started this process.
fn asked_for() -> Option<PathBuf> {
    std::env::args_os()
        .skip_while(|arg| arg != ARG)
        .nth(1)
        .map(PathBuf::from)
}

#[test]
#[ignore = "not a test: the helper process of the other tests"]
fn the_helper_itself() {
    if let Some(path) = asked_for() {
        serve(path);
    }
}

#[test]
#[ignore = "not a test: an app that another test kills while it reads"]
fn an_app_that_reads() {
    if let Some(path) = asked_for() {
        let _ = read(&path, &AtomicBool::new(false));
    }
}

#[cfg(unix)]
mod on_unix {
    use super::*;
    use crate::testsupport::contracts::lease_lines;
    use crate::testsupport::pdfgen::{build_pdf, build_pdf_locked, build_pdf_with};
    use std::fs;
    use tempfile::TempDir;

    const NOT_SAFE: &str = "PDF extraction error: This PDF can't be read safely";
    const DEEP: usize = 100_000;

    fn read_now(path: &Path) -> AppResult<PdfExtractionResult> {
        read(path, &AtomicBool::new(false))
    }

    fn run_now(command: Command, limits: Limits) -> Result<Answer, Stop> {
        run(command, &limits, &AtomicBool::new(false))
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
        assert!(Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        (dir, path)
    }

    /// A stand-in for the helper: a shell script, with `text` as its first argument.
    fn script(script: &str, text: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sh", text]);
        command
    }

    fn within_ten_seconds<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(10) {
            if let Some(found) = look() {
                return found;
            }
            thread::sleep(TICK);
        }
        panic!("waited too long for: {what}");
    }

    /// The process `parent` started to read `path`.
    fn helper_of(parent: u32, path: &Path) -> i32 {
        within_ten_seconds("the helper to start", || {
            let found = Command::new("pgrep")
                .args(["-f", "-P", &parent.to_string()])
                .arg(path)
                .output()
                .unwrap();
            String::from_utf8(found.stdout).unwrap().trim().parse().ok()
        })
    }

    /// Gone and reaped: a process that ended but was not reaped still has its number.
    fn is_gone(pid: i32) -> bool {
        unsafe { system::kill(pid, 0) != 0 }
    }

    fn wait_until_gone(pid: i32) {
        within_ten_seconds("the helper to end", || is_gone(pid).then_some(()));
    }

    fn nested(open: &str, close: &str) -> String {
        format!("{}1{}", open.repeat(DEEP), close.repeat(DEEP))
    }

    fn in_an_object_stream(object: String) -> String {
        let body = format!("9 0 {object}");
        format!(
            "<< /Type /ObjStm /N 1 /First 4 /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        )
    }

    #[test]
    fn a_file_that_ends_its_reader_does_not_end_the_app() {
        let arrays = nested("[", "]");
        let dictionaries = nested("<</A ", ">>");
        for object in [
            in_an_object_stream(arrays.clone()),
            in_an_object_stream(dictionaries.clone()),
            arrays,
            dictionaries,
        ] {
            let (_dir, path) = file("deep.pdf", &build_pdf_with(&lease_lines(1, &[]), object));
            // Read directly, it really ends a process, and for this reason.
            let mut child = command(&path)
                .unwrap()
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let _held_open = child.stdin.take();
            let ended = child.wait_with_output().unwrap();
            assert_eq!(ended.status.code(), Some(system::ABORTED));
            let words = String::from_utf8_lossy(&ended.stderr);
            assert!(words.contains("overflowed its stack"), "{words}");

            assert_eq!(read_now(&path).unwrap_err().to_string(), NOT_SAFE);
        }
    }

    #[test]
    fn the_helper_gives_exactly_what_direct_reading_gives() {
        let many = build_pdf(&lease_lines(120, &[]));
        let cut = many[..many.len() / 2].to_vec();
        let files = [
            ("normal", build_pdf(&lease_lines(3, &[]))),
            ("many pages", many),
            (
                "a blank page",
                build_pdf(&[lease_lines(1, &[]).remove(0), vec![]]),
            ),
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
            let (helper, direct) = (
                read_now(path).unwrap_err(),
                read_in_this_process(path).unwrap_err(),
            );
            assert_eq!(format!("{helper:?}"), format!("{direct:?}"));
        }
    }

    #[test]
    fn any_file_name_works() {
        let pdf = build_pdf(&lease_lines(1, &[]));
        for name in [
            "two words.pdf",
            "-dash.pdf",
            "--exact",
            "it's \"é\" 契約.pdf",
        ] {
            let (_dir, path) = file(name, &pdf);
            assert_eq!(read_now(&path).unwrap().page_count, Some(1), "{name}");
        }
        // The dash first in the argument itself. The name exists nowhere, so the file is missed.
        let missing = read_now(Path::new("-no-such-file.pdf")).unwrap_err();
        assert!(matches!(missing, AppError::Io(e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn a_helper_that_takes_too_long_is_ended_with_all_it_started() {
        let (dir, path) = endless();
        let limits = || Limits {
            time: Duration::from_millis(500),
            ..LIMITS
        };
        let started = Instant::now();
        let stop = run_now(command(&path).unwrap(), limits()).unwrap_err();
        assert!(matches!(stop, Stop::TooSlow), "{stop:?}");
        assert!(started.elapsed() < Duration::from_secs(10));

        let note = dir.path().join("pid");
        let family = script(
            "/bin/sleep 600 & echo $! > \"$1\"; wait",
            note.to_str().unwrap(),
        );
        assert!(matches!(run_now(family, limits()), Err(Stop::TooSlow)));
        wait_until_gone(fs::read_to_string(note).unwrap().trim().parse().unwrap());
    }

    #[test]
    fn a_helper_that_grows_too_big_is_ended() {
        // Two bytes of the file become one object of about a hundred bytes in memory.
        let numbers = format!("[{}]", "0 ".repeat(3_000_000));
        let (_dir, path) = file("big.pdf", &build_pdf_with(&lease_lines(1, &[]), numbers));
        let small = Limits {
            memory: 150 * 1024 * 1024,
            ..LIMITS
        };
        let stop = run_now(command(&path).unwrap(), small).unwrap_err();
        assert!(matches!(stop, Stop::TooMuchMemory), "{stop:?}");
        // It was the limit: with the real one the same file is read.
        assert_eq!(read_now(&path).unwrap().page_count, Some(1));
    }

    #[test]
    fn a_helper_killed_from_outside_is_an_error_and_is_reaped() {
        let (_dir, path) = endless();
        let reading = thread::spawn({
            let path = path.clone();
            move || read_now(&path)
        });
        let pid = helper_of(std::process::id(), &path);
        unsafe { system::kill(pid, system::SIGKILL) };
        assert_eq!(reading.join().unwrap().unwrap_err().to_string(), NOT_SAFE);
        assert!(is_gone(pid));
    }

    #[test]
    fn a_cancelled_reading_ends_its_helper_and_never_held_up_another() {
        let (_dir, path) = endless();
        let reading =
            tauri::async_runtime::spawn(crate::documents::pdf::read_blocking(path.clone()));
        let pid = helper_of(std::process::id(), &path);

        let others: Vec<_> = (1..4)
            .map(|pages| {
                thread::spawn(move || {
                    let (_dir, path) = file("other.pdf", &build_pdf(&lease_lines(pages, &[])));
                    assert_eq!(
                        read_now(&path).unwrap(),
                        read_in_this_process(&path).unwrap()
                    );
                })
            })
            .collect();
        for other in others {
            other.join().unwrap();
        }
        assert!(!is_gone(pid), "the first is still reading");

        reading.abort();
        wait_until_gone(pid);
    }

    #[test]
    fn the_helper_ends_when_the_app_is_killed() {
        let (_dir, path) = endless();
        let mut app = Command::new(std::env::current_exe().unwrap())
            .args(only("an_app_that_reads"))
            .arg(ARG)
            .arg(&path)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = helper_of(app.id(), &path);
        app.kill().unwrap();
        app.wait().unwrap();
        wait_until_gone(pid);
    }

    #[test]
    fn only_a_whole_answer_counts() {
        let answer = Answer::Read(PdfExtractionResult {
            text: "% \u{0} é\n契約".into(),
            page_count: Some(1),
            pages: vec!["% \u{0} é\n契約".into()],
        });
        let mark = std::str::from_utf8(MARK).unwrap();
        let json = serde_json::to_string(&answer).unwrap();
        let whole = format!("a line of a library{mark}{json}");
        let say = |text: &str| script("printf %s \"$1\" >&2", text);

        assert_eq!(run_now(say(&whole), LIMITS).unwrap(), answer);
        let half = &whole[..whole.len() - 3];
        for wrong in [
            "",
            "rubbish",
            json.as_str(),
            half,
            mark,
            &format!("{whole} more"),
        ] {
            assert!(
                matches!(run_now(say(wrong), LIMITS), Err(Stop::Died)),
                "{wrong}"
            );
        }
        let short = Limits {
            answer: whole.len() as u64 - 1,
            ..LIMITS
        };
        assert!(matches!(
            run_now(say(&whole), short),
            Err(Stop::AnswerTooLong)
        ));

        // What the tests were started with does not reach the helper.
        std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo");
        let bare = script(
            "[ -z \"$CARGO_MANIFEST_DIR\" ] && printf %s \"$1\" >&2",
            &whole,
        );
        assert_eq!(run_now(bare, LIMITS).unwrap(), answer);
    }

    #[test]
    fn a_program_that_cannot_start_is_not_the_fault_of_the_file() {
        let stop = run_now(Command::new("/nonexistent/program"), LIMITS).unwrap_err();
        assert!(matches!(stop, Stop::NotStarted(_)), "{stop:?}");
    }
}
