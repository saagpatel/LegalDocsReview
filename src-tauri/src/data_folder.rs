//! The data folder of the open database. A path can lead somewhere else later, for example when the
//! folder is a link that is pointed at a copy of it. So the app opens the folder once, at the start,
//! and deletes only through that.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DataFolder {
    pub path: PathBuf,
    #[cfg(unix)]
    open: std::fs::File,
}

/// What became of a file that was to be removed.
#[derive(Debug, PartialEq)]
pub enum Removed {
    Yes,
    /// It, or the folder it was in, is a link, or it is a folder. The app has put none there, and a
    /// link may lead to the files of another installation.
    NotAPlainFile,
    /// This system has no way that is known to be safe.
    #[cfg_attr(unix, allow(dead_code))]
    NotHere,
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;

    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    /// Whether the entry itself, and not what a link leads to, is of this kind.
    fn is(folder: &File, name: &CStr, kind: libc::mode_t) -> io::Result<bool> {
        // SAFETY: all-zero is a valid `stat`, and all arguments live through the call.
        let mut found: libc::stat = unsafe { std::mem::zeroed() };
        checked(unsafe { libc::fstatat(folder.as_raw_fd(), name.as_ptr(), &mut found, libc::AT_SYMLINK_NOFOLLOW) })?;
        Ok(found.st_mode & libc::S_IFMT == kind)
    }

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let open = File::open(path)?;
            Ok(Self { path: path.into(), open })
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self { path: self.path.clone(), open: self.open.try_clone()? })
        }

        /// Whether the path still leads to the folder that was opened.
        pub fn is_at_its_path(&self) -> io::Result<bool> {
            let (now, then) = (std::fs::metadata(&self.path)?, self.open.metadata()?);
            Ok((now.dev(), now.ino()) == (then.dev(), then.ino()))
        }

        /// Removes a plain file from a folder in this one. Both stay open to the end, so nothing can
        /// take their place meanwhile. If a link takes the place of the file right after the look,
        /// at most the link itself is removed, and never what it leads to.
        pub fn remove(&self, folder: &str, file: &str) -> io::Result<Removed> {
            let (folder, file) = (CString::new(folder)?, CString::new(file)?);
            if is(&self.open, &folder, libc::S_IFLNK)? {
                return Ok(Removed::NotAPlainFile);
            }
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: the name lives through the call, and nobody else owns the new descriptor.
            let folder = unsafe { File::from_raw_fd(checked(libc::openat(self.open.as_raw_fd(), folder.as_ptr(), flags))?) };
            if !is(&folder, &file, libc::S_IFREG)? {
                return Ok(Removed::NotAPlainFile);
            }
            // SAFETY: `folder` stays open and the name lives through the call.
            checked(unsafe { libc::unlinkat(folder.as_raw_fd(), file.as_ptr(), 0) })?;
            Ok(Removed::Yes)
        }
    }
}

#[cfg(not(unix))]
impl DataFolder {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self { path: path.into() })
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Self::open(&self.path)
    }

    pub fn is_at_its_path(&self) -> io::Result<bool> {
        Ok(true)
    }

    /// Between a look and a delete the path could come to lead to another installation.
    pub fn remove(&self, _folder: &str, _file: &str) -> io::Result<Removed> {
        Ok(Removed::NotHere)
    }
}
