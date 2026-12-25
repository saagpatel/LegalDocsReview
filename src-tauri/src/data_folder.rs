//! The data folder of the app, opened once at the start. A path can lead somewhere else later, for
//! example to a copy of the folder. So a link to the folder is followed only once, and what must not
//! be mistaken for a file of another installation is opened in the open folder, not by its path.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DataFolder {
    /// On macOS and Linux the real path, without links.
    pub path: PathBuf,
    #[cfg(unix)]
    open: File,
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    /// Opens an entry of an open folder. A link is refused, and nobody waits for a pipe.
    fn open_in(folder: &File, name: &str, flags: libc::c_int) -> io::Result<File> {
        let name = CString::new(name)?;
        let flags = flags | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
        let rights: libc::c_uint = 0o600;
        // SAFETY: the name lives through the call, and nobody else owns the new descriptor.
        Ok(unsafe { File::from_raw_fd(checked(libc::openat(folder.as_raw_fd(), name.as_ptr(), flags, rights))?) })
    }

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let path = std::fs::canonicalize(path)?;
            let open = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&path)?;
            Ok(Self { path, open })
        }

        /// Opens a plain file in the folder itself to write to it, and makes it if there is none.
        pub fn open_or_create(&self, name: &str) -> io::Result<File> {
            let file = open_in(&self.open, name, libc::O_RDWR | libc::O_CREAT)?;
            if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other(format!("{name} is not a file"))) }
        }

        /// Whether the path of this name leads to the plain file that is in the open folder. The file
        /// is not opened: to close it again would end the locks that SQLite has on it.
        pub fn holds(&self, name: &str) -> io::Result<bool> {
            let by_path = std::fs::symlink_metadata(self.path.join(name))?;
            let name = CString::new(name)?;
            // SAFETY: all-zero is a valid `stat`, and all arguments live through the call.
            let mut own: libc::stat = unsafe { std::mem::zeroed() };
            checked(unsafe { libc::fstatat(self.open.as_raw_fd(), name.as_ptr(), &mut own, libc::AT_SYMLINK_NOFOLLOW) })?;
            Ok(by_path.is_file() && (own.st_dev as u64, own.st_ino as u64) == (by_path.dev(), by_path.ino()))
        }
    }
}

/// Here everything goes by the path.
#[cfg(not(unix))]
impl DataFolder {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self { path: path.into() })
    }

    pub fn open_or_create(&self, name: &str) -> io::Result<File> {
        File::options().create(true).truncate(false).write(true).open(self.path.join(name))
    }

    pub fn holds(&self, name: &str) -> io::Result<bool> {
        Ok(std::fs::symlink_metadata(self.path.join(name))?.is_file())
    }
}
