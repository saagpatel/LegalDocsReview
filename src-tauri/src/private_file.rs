//! Files that hold contract text.

use std::fs::File;
use std::io;
use std::path::Path;

/// Creates a file that only its owner can read, from the first moment on. Fails when the path is
/// already taken, so nothing is ever replaced.
pub(crate) fn create_new(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
