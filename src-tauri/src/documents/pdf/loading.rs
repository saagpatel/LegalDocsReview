//! Loads a file in a thread of its own, because a disk that no longer answers can hold a thread for
//! ever, and nothing can end that thread.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::AppResult;

pub(super) const LIMIT: Duration = Duration::from_secs(30);
const NO_ANSWER: &str = "The disk with the PDF of this document does not answer. Please open the document again later";

/// The files whose loading has not ended.
static LOADING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Loading(PathBuf);

impl Drop for Loading {
    fn drop(&mut self) {
        LOADING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Waits for `load` no longer than the limit, and not when nobody wants the answer any more. While an
/// earlier thread still tries to load the same file, there is no second one.
pub(super) fn within(
    limit: Duration,
    cancelled: &AtomicBool,
    file: PathBuf,
    load: impl FnOnce() -> AppResult<Vec<u8>> + Send + 'static,
) -> AppResult<Vec<u8>> {
    let no_answer = || Err(io::Error::other(NO_ANSWER).into());
    if !LOADING.lock().unwrap_or_else(|e| e.into_inner()).insert(file.clone()) {
        return no_answer();
    }
    let mark = Loading(file);
    let (done, loaded) = mpsc::channel();
    thread::spawn(move || {
        let bytes = load();
        drop(mark);
        let _ = done.send(bytes);
    });
    let started = Instant::now();
    while started.elapsed() < limit && !cancelled.load(Ordering::Relaxed) {
        match loaded.recv_timeout(super::helper::TICK) {
            Ok(bytes) => return bytes,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    no_answer()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::pdf::helper;
    use crate::testsupport::contracts::lease_lines;
    use crate::testsupport::pdfgen::build_pdf;
    use std::sync::Arc;

    const LONG: Duration = Duration::from_secs(600);

    /// A disk that answers only when the other end of the channel is gone.
    fn stuck() -> (mpsc::Sender<()>, impl FnOnce() -> AppResult<Vec<u8>> + Send + 'static) {
        let (answer, disk) = mpsc::channel();
        (answer, move || {
            let _ = disk.recv();
            Ok(b"late".to_vec())
        })
    }

    fn within_two_minutes<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, ended) = mpsc::channel();
        thread::spawn(move || done.send(work()));
        ended.recv_timeout(Duration::from_secs(120)).expect("it waits for ever")
    }

    #[test]
    fn a_disk_that_does_not_answer_lets_the_next_pdf_through() {
        let (_answer, load) = stuck();
        let (its_turn, is_its_turn) = mpsc::channel();
        let first = thread::spawn(move || {
            let never = AtomicBool::new(false);
            let load = || {
                its_turn.send(()).unwrap();
                within(Duration::from_secs(1), &never, "first".into(), load)
            };
            helper::read(load, &never)
        });
        is_its_turn.recv().unwrap();
        let next = build_pdf(&lease_lines(1, &[]));
        assert!(within_two_minutes(move || helper::read(|| Ok(next), &AtomicBool::new(false))).is_ok());
        assert!(first.join().unwrap().unwrap_err().to_string().contains("does not answer"));
    }

    #[test]
    fn the_app_reads_every_pdf_this_way() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lease.pdf");
        std::fs::write(&path, build_pdf(&lease_lines(1, &[]))).unwrap();
        let pdf = crate::documents::store::StoredPdf::at(&path);
        LOADING.lock().unwrap().insert(path);
        let refused = tauri::async_runtime::block_on(crate::documents::pdf::read_blocking(pdf)).unwrap_err();
        assert!(refused.to_string().contains("does not answer"), "{refused}");
    }

    #[test]
    fn cancelling_ends_the_wait() {
        let (_answer, load) = stuck();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let waits = move || within_two_minutes(move || within(LONG, &flag, "cancelled".into(), load).is_err());
        let waits = thread::spawn(waits);
        thread::sleep(Duration::from_millis(200));
        assert!(!waits.is_finished());
        cancelled.store(true, Ordering::Relaxed);
        assert!(waits.join().unwrap());
    }

    #[test]
    fn a_file_that_is_still_being_loaded_gets_no_second_thread() {
        let never = AtomicBool::new(false);
        let (answer, load) = stuck();
        assert!(within(Duration::from_millis(100), &never, "one".into(), load).is_err());
        let again = within(LONG, &never, "one".into(), || Ok(b"second".to_vec())).unwrap_err();
        assert!(again.to_string().contains("does not answer"), "{again}");
        // Another file is loaded meanwhile, and this one again when its thread has ended.
        assert_eq!(within(LONG, &never, "another".into(), || Ok(b"a".to_vec())).unwrap(), b"a");
        drop(answer);
        within_two_minutes(|| while LOADING.lock().unwrap().contains(&PathBuf::from("one")) { thread::sleep(Duration::from_millis(10)) });
        assert_eq!(within(LONG, &never, "one".into(), || Ok(b"b".to_vec())).unwrap(), b"b");
    }
}
