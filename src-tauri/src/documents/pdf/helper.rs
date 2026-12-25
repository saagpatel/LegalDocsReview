//! Reads a PDF in a process of its own: this program, started again with one hidden argument. A
//! file that ends its reader (a stack that runs out cannot be caught) then ends the helper, and the
//! app stays open.
//!
//! The helper gets the path as an argument and answers through a pipe, so no contract text reaches
//! the disk, the arguments or a log. Its stdin is a pipe the app only holds open: when the app goes
//! away for any reason that pipe closes, and the helper ends itself.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{read_in_this_process, PdfExtractionResult, CRASHED};
use crate::error::{AppError, AppResult};

const ARG: &str = "--read-one-pdf-for-the-app";

/// Stands before the answer. The libraries may print a line of their own first. The answer is JSON,
/// where a line break is always escaped, so this cannot appear inside it.
const MARK: &[u8] = b"\n%answer of the pdf helper%\n";

/// The stack the reader has always had (a blocking thread of the app), so it reads the same files.
const STACK: usize = 2 * 1024 * 1024;

/// How often the app looks at the helper's size and the clock.
const TICK: Duration = Duration::from_millis(20);

/// After this many looks in a row without an answer about its size, the helper is stopped.
const BLIND_TICKS: u32 = 50;

struct Limits {
    time: Duration,
    memory: u64,
    answer: u64,
}

const LIMITS: Limits = Limits {
    time: Duration::from_secs(120),
    memory: 2 * 1024 * 1024 * 1024,
    answer: 64 * 1024 * 1024,
};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
enum Answer {
    Read(PdfExtractionResult),
    /// `AppError::PdfExtraction`, with its words.
    Unreadable(String),
    /// `AppError::Io`: the system's error number, or the words when there is none.
    File(Option<i32>, String),
}

/// Why there is no answer.
#[derive(Debug)]
enum Stop {
    NotStarted(io::Error),
    Died,
    TooSlow,
    TooMuchMemory,
    AnswerTooLong,
    Cancelled,
}

pub(super) fn read(path: &Path, cancelled: &AtomicBool) -> AppResult<PdfExtractionResult> {
    match command(path)
        .map_err(Stop::NotStarted)
        .and_then(|c| run(c, &LIMITS, cancelled))
    {
        Ok(Answer::Read(result)) => Ok(result),
        Ok(Answer::Unreadable(words)) => Err(AppError::PdfExtraction(words)),
        Ok(Answer::File(Some(number), _)) => Err(io::Error::from_raw_os_error(number).into()),
        Ok(Answer::File(None, words)) => Err(io::Error::other(words).into()),
        // Not the file's fault, so it is not remembered as unreadable.
        Err(Stop::NotStarted(e)) => Err(e.into()),
        Err(why) => {
            log::warn!("pdf helper: no answer ({why:?})");
            Err(AppError::PdfExtraction(
                "This PDF can't be read safely".into(),
            ))
        }
    }
}

fn command(path: &Path) -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    // Under test this program is the test runner, and one of its tests is the helper.
    #[cfg(test)]
    command.args(tests::only("the_helper_itself"));
    command.arg(ARG).arg(path);
    Ok(command)
}

/// A started helper. However the reading ends, the helper and all it started are killed and reaped.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        // The number stays taken until `wait`, so this cannot reach another process.
        #[cfg(unix)]
        unsafe {
            system::kill(-(self.0.id() as i32), system::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(mut command: Command, limits: &Limits, cancelled: &AtomicBool) -> Result<Answer, Stop> {
    // One start at a time: a helper started in the same moment could inherit the pipes of this one
    // and hold them open.
    static STARTING: Mutex<()> = Mutex::new(());

    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env_clear();
    // Where the system finds its own libraries: an AppImage on Linux, any program on Windows.
    for name in ["LD_LIBRARY_PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut helper = {
        let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        Helper(command.spawn().map_err(Stop::NotStarted)?)
    };

    // Read while the helper runs, or a long answer would fill the pipe and block it.
    let pipe = helper.0.stderr.take().ok_or(Stop::Died)?;
    let (done, finished) = mpsc::channel();
    let most = limits.answer;
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe.take(most + 1).read_to_end(&mut bytes);
        let _ = done.send(read.map(|_| bytes));
    });

    let started = Instant::now();
    let mut blind = 0;
    let bytes = loop {
        match finished.recv_timeout(TICK) {
            Ok(Ok(bytes)) => break bytes,
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Stop::Died),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        if started.elapsed() >= limits.time {
            return Err(Stop::TooSlow);
        }
        blind = match system::memory_of(helper.0.id()) {
            Some(size) if size > limits.memory => return Err(Stop::TooMuchMemory),
            Some(_) => 0,
            None if blind == BLIND_TICKS => return Err(Stop::TooMuchMemory),
            None => blind + 1,
        };
    };
    drop(helper);

    if bytes.len() as u64 > most {
        return Err(Stop::AnswerTooLong);
    }
    let at = bytes
        .windows(MARK.len())
        .position(|w| w == MARK)
        .ok_or(Stop::Died)?;
    serde_json::from_slice(&bytes[at + MARK.len()..]).map_err(|_| Stop::Died)
}

/// The first thing `main` does. In a helper it reads the one PDF and never returns; otherwise it
/// does nothing.
pub fn read_pdf_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == ARG) {
        serve(args.next().unwrap_or_default().into());
    }
}

fn serve(path: PathBuf) -> ! {
    // Without this a crash would leave a crash report or a core file, with contract text in it.
    #[cfg(unix)]
    unsafe {
        system::signal(system::SIGABRT, end_quietly);
    }
    // The app never writes here. This returns when the app has closed the pipe, or is gone.
    thread::spawn(|| {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        system::end(1);
    });
    let reading = thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || read_in_this_process(&path));
    let answer = match reading.map(|r| r.join()) {
        Ok(Ok(Ok(result))) => Answer::Read(result),
        Ok(Ok(Err(AppError::PdfExtraction(words)))) => Answer::Unreadable(words),
        Ok(Ok(Err(AppError::Io(e)))) => Answer::File(e.raw_os_error(), e.to_string()),
        Ok(Ok(Err(e))) => Answer::File(None, e.to_string()),
        Ok(Err(_panic)) => Answer::Unreadable(CRASHED.into()),
        Err(e) => Answer::File(e.raw_os_error(), e.to_string()),
    };
    let mut bytes = MARK.to_vec();
    let sent = serde_json::to_writer(&mut bytes, &answer).is_ok()
        && io::stderr().write_all(&bytes).is_ok();
    system::end(if sent { 0 } else { 1 })
}

#[cfg(unix)]
extern "C" fn end_quietly(_signal: i32) {
    system::end(system::ABORTED)
}

#[cfg(unix)]
mod system {
    pub const SIGKILL: i32 = 9;
    pub const SIGABRT: i32 = 6;
    /// The exit code a shell shows for a program that aborted.
    pub const ABORTED: i32 = 128 + SIGABRT;

    extern "C" {
        pub fn kill(pid: i32, signal: i32) -> i32;
        pub fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
        fn _exit(code: i32) -> !;
        #[cfg(target_os = "macos")]
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }

    /// Ends at once, without the exit steps of the libraries the app links.
    pub fn end(code: i32) -> ! {
        unsafe { _exit(code) }
    }

    /// The memory a process takes, compressed and swapped memory included. macOS does not enforce
    /// `setrlimit` for memory, so the app looks from outside.
    #[cfg(target_os = "macos")]
    pub fn memory_of(pid: u32) -> Option<u64> {
        // `struct rusage_info_v0` of <sys/resource.h>: a 16 byte id, then ten 64 bit numbers, the
        // eighth of them `ri_phys_footprint`, the size Activity Monitor shows.
        let mut info = [0u64; 12];
        let failed = unsafe { proc_pid_rusage(pid as i32, 0, info.as_mut_ptr()) };
        (failed == 0).then_some(info[9])
    }

    #[cfg(not(target_os = "macos"))]
    pub fn memory_of(pid: u32) -> Option<u64> {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let kilobytes = |name| {
            let line = status.lines().find_map(|l| l.strip_prefix(name))?;
            line.split_whitespace().next()?.parse::<u64>().ok()
        };
        // A helper that is just ending has neither line.
        Some((kilobytes("VmRSS:").unwrap_or(0) + kilobytes("VmSwap:").unwrap_or(0)) * 1024)
    }
}

#[cfg(not(unix))]
mod system {
    pub fn end(code: i32) -> ! {
        std::process::exit(code)
    }

    /// Not measured here: only the time limit holds.
    pub fn memory_of(_pid: u32) -> Option<u64> {
        Some(0)
    }
}

#[cfg(test)]
mod tests;
