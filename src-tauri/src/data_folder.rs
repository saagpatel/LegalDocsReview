//! The data folder of the open database. A path can lead somewhere else later, for example when the
//! folder is a link that is pointed at a copy of it. So the app opens the folder once, at the start,
//! and saves and deletes contracts only through that.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DataFolder {
    pub path: PathBuf,
    #[cfg(unix)]
    open: std::fs::File,
}

/// A folder in the data folder, open for as long as one file is written there.
pub struct OpenFolder(#[cfg(unix)] std::fs::File, #[cfg(not(unix))] PathBuf);

/// What became of a file that was to be removed. Which of these can come depends on the system.
#[derive(Debug, PartialEq)]
#[allow(dead_code)]
pub enum Removed {
    Yes,
    /// It, or the folder it was in, is a link, or it is a folder. The app has put none there, and a
    /// link may lead to the files of another installation.
    NotAPlainFile,
    /// It is there, but this system has no way that is known to be safe.
    NotHere,
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs::{File, Metadata};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::MetadataExt;

    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    /// What a name in a folder leads to, or with `AT_SYMLINK_NOFOLLOW` the entry itself.
    fn look(folder: &File, name: &CStr, flags: libc::c_int) -> io::Result<libc::stat> {
        // SAFETY: all-zero is a valid `stat`, and all arguments live through the call.
        let mut found: libc::stat = unsafe { std::mem::zeroed() };
        checked(unsafe { libc::fstatat(folder.as_raw_fd(), name.as_ptr(), &mut found, flags) })?;
        Ok(found)
    }

    /// Whether the entry itself, and not what a link leads to, is of this kind.
    fn is(folder: &File, name: &CStr, kind: libc::mode_t) -> io::Result<bool> {
        Ok(look(folder, name, libc::AT_SYMLINK_NOFOLLOW)?.st_mode & libc::S_IFMT == kind)
    }

    /// Not a link, because one may lead to the files of another installation.
    fn open_folder(parent: &File, name: &CStr) -> io::Result<OpenFolder> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: the name lives through the call, and nobody else owns the new descriptor.
        let folder = unsafe { File::from_raw_fd(checked(libc::openat(parent.as_raw_fd(), name.as_ptr(), flags))?) };
        Ok(OpenFolder(folder))
    }

    impl OpenFolder {
        /// Creates a file that only its owner can read. Nothing that is there is ever replaced.
        pub fn create(&self, file: &str) -> io::Result<File> {
            let file = CString::new(file)?;
            let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
            let rights: libc::c_uint = 0o600;
            // SAFETY: as in `open_folder`.
            Ok(unsafe { File::from_raw_fd(checked(libc::openat(self.0.as_raw_fd(), file.as_ptr(), flags, rights))?) })
        }

        /// Removes a plain file. If a link takes its place right after the look, at most the link
        /// itself is removed, and never what it leads to.
        pub fn remove(&self, file: &str) -> io::Result<Removed> {
            let file = CString::new(file)?;
            if !is(&self.0, &file, libc::S_IFREG)? {
                return Ok(Removed::NotAPlainFile);
            }
            // SAFETY: the folder stays open and the name lives through the call.
            checked(unsafe { libc::unlinkat(self.0.as_raw_fd(), file.as_ptr(), 0) })?;
            Ok(Removed::Yes)
        }
    }

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let open = File::open(path)?;
            Ok(Self { path: path.into(), open })
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self { path: self.path.clone(), open: self.open.try_clone()? })
        }

        /// Whether this file is the one that has this name in the folder itself, and not one that a
        /// link there leads to. The path of the folder is not asked, because it can lead elsewhere
        /// and back again between two looks.
        pub fn holds(&self, name: &str, file: &Metadata) -> io::Result<bool> {
            let found = look(&self.open, &CString::new(name)?, libc::AT_SYMLINK_NOFOLLOW)?;
            Ok(found.st_mode & libc::S_IFMT == libc::S_IFREG && (found.st_dev as u64, found.st_ino as u64) == (file.dev(), file.ino()))
        }

        /// Whether the path still leads to the folder that was opened.
        pub fn is_at_its_path(&self) -> io::Result<bool> {
            Ok(is_same(&std::fs::metadata(&self.path)?, &self.open.metadata()?))
        }

        /// Opens a folder in this one to save a file there, and makes it if there is none.
        pub fn to_write(&self, folder: &str) -> io::Result<OpenFolder> {
            let folder = CString::new(folder)?;
            // SAFETY: the name lives through the call.
            match checked(unsafe { libc::mkdirat(self.open.as_raw_fd(), folder.as_ptr(), 0o777) }) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
                _ => open_folder(&self.open, &folder),
            }
        }

        /// Removes a plain file from a folder in this one, which must not be a link. Both folders
        /// stay open to the end, so nothing can take their place meanwhile.
        pub fn remove(&self, folder: &str, file: &str) -> io::Result<Removed> {
            let folder = CString::new(folder)?;
            if is(&self.open, &folder, libc::S_IFLNK)? {
                return Ok(Removed::NotAPlainFile);
            }
            open_folder(&self.open, &folder)?.remove(file)
        }
    }

    pub fn is_same(one: &Metadata, other: &Metadata) -> bool {
        (one.dev(), one.ino()) == (other.dev(), other.ino())
    }
}

#[cfg(unix)]
pub use unix::is_same;

/// Not asked here.
#[cfg(not(unix))]
pub fn is_same(_one: &std::fs::Metadata, _other: &std::fs::Metadata) -> bool {
    true
}

#[cfg(not(unix))]
impl OpenFolder {
    pub fn create(&self, file: &str) -> io::Result<std::fs::File> {
        crate::private_file::create_new(&self.0.join(file))
    }

    /// Only for a file that was just made here, under a name that nobody else has.
    pub fn remove(&self, file: &str) -> io::Result<Removed> {
        std::fs::remove_file(self.0.join(file)).map(|()| Removed::Yes)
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

    /// Nothing is deleted here, so it does not matter.
    pub fn holds(&self, _name: &str, _file: &std::fs::Metadata) -> io::Result<bool> {
        Ok(true)
    }

    pub fn is_at_its_path(&self) -> io::Result<bool> {
        Ok(true)
    }

    pub fn to_write(&self, folder: &str) -> io::Result<OpenFolder> {
        let folder = self.path.join(folder);
        std::fs::create_dir_all(&folder)?;
        let is_folder = std::fs::symlink_metadata(&folder)?.is_dir();
        is_folder.then_some(OpenFolder(folder)).ok_or(io::ErrorKind::NotADirectory.into())
    }

    /// Between a look and a delete the path could come to lead to another installation.
    pub fn remove(&self, folder: &str, file: &str) -> io::Result<Removed> {
        std::fs::symlink_metadata(self.path.join(folder).join(file)).map(|_| Removed::NotHere)
    }
}
