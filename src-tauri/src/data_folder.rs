//! The data folder of the app, opened once at the start. A path can lead somewhere else later, for
//! example to a copy of the folder. What is opened in the open folder stays in this one.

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
    use std::ffi::{CStr, CString};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    // Where numbers have 32 bits, the usual ones fail for big files and for big file numbers.
    #[cfg(target_os = "linux")]
    use libc::{fstatat64 as fstatat, openat64 as openat, stat64 as stat};
    #[cfg(not(target_os = "linux"))]
    use libc::{fstatat, openat, stat};

    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    /// Opens an entry of an open folder. A link is refused, and nobody waits for a pipe.
    fn open_in(folder: &File, name: &str, flags: libc::c_int, rights: libc::c_uint) -> io::Result<File> {
        let name = CString::new(name)?;
        let flags = flags | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: the name lives through the call, and nobody else owns the new descriptor.
        Ok(unsafe { File::from_raw_fd(checked(openat(folder.as_raw_fd(), name.as_ptr(), flags, rights))?) })
    }

    /// What is known about an entry of an open folder.
    fn look(folder: &File, name: &CStr, flags: libc::c_int) -> io::Result<stat> {
        // SAFETY: all-zero is a valid `stat`, and all arguments live through the call.
        let mut found: stat = unsafe { std::mem::zeroed() };
        checked(unsafe { fstatat(folder.as_raw_fd(), name.as_ptr(), &mut found, flags) })?;
        Ok(found)
    }

    /// Opens a folder also when its owner may write in it but not list it.
    #[cfg(target_os = "macos")]
    const TO_WORK_IN: libc::c_int = libc::O_SEARCH;
    #[cfg(target_os = "linux")]
    const TO_WORK_IN: libc::c_int = libc::O_PATH;
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    const TO_WORK_IN: libc::c_int = 0;

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let path = std::fs::canonicalize(path)?;
            let open = File::options().read(true).custom_flags(TO_WORK_IN | libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&path)?;
            Ok(Self { path, open })
        }

        /// Opens a plain file in the folder itself to write to it, and makes it if there is none.
        pub fn open_or_create(&self, name: &str) -> io::Result<File> {
            let file = open_in(&self.open, name, libc::O_WRONLY | libc::O_CREAT, 0o666).map_err(|error| {
                match look(&self.open, &CString::new(name).unwrap_or_default(), libc::AT_SYMLINK_NOFOLLOW) {
                    Ok(found) if found.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                        io::Error::other(format!("{} is a link. The app needs the real file in its place.", self.path.join(name).display()))
                    }
                    _ => error,
                }
            })?;
            if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other(format!("{name} is not a file"))) }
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
}
