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

/// A folder in the data folder, open for as long as something is done with its files.
pub struct OpenFolder(#[cfg(unix)] File, #[cfg(not(unix))] PathBuf);

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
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

    /// What is known about the entry itself, not about what a link leads to.
    fn look(folder: &File, name: &CStr) -> io::Result<libc::stat> {
        // SAFETY: all-zero is a valid `stat`, and all arguments live through the call.
        let mut found: libc::stat = unsafe { std::mem::zeroed() };
        checked(unsafe { libc::fstatat(folder.as_raw_fd(), name.as_ptr(), &mut found, libc::AT_SYMLINK_NOFOLLOW) })?;
        Ok(found)
    }

    fn plain(name: &str, file: File) -> io::Result<File> {
        if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other(format!("{name} is not a file"))) }
    }

    impl OpenFolder {
        /// Creates a file that only its owner can read. Nothing that is there is ever replaced.
        pub fn create(&self, name: &str) -> io::Result<File> {
            open_in(&self.0, name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)
        }

        pub fn open(&self, name: &str) -> io::Result<File> {
            plain(name, open_in(&self.0, name, libc::O_RDONLY)?)
        }

        /// Removes a plain file. If a link takes its place right after the look, at most the link
        /// itself is removed, and never what it leads to.
        pub fn remove(&self, name: &str) -> io::Result<()> {
            let name = CString::new(name)?;
            if look(&self.0, &name)?.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Err(io::Error::other("there is a link or a folder in its place"));
            }
            // SAFETY: the folder stays open and the name lives through the call.
            checked(unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) }).map(|_| ())
        }
    }

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let path = std::fs::canonicalize(path)?;
            let open = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&path)?;
            Ok(Self { path, open })
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self { path: self.path.clone(), open: self.open.try_clone()? })
        }

        /// Opens a plain file in the folder itself to write to it, and makes it if there is none.
        pub fn open_or_create(&self, name: &str) -> io::Result<File> {
            plain(name, open_in(&self.open, name, libc::O_RDWR | libc::O_CREAT)?)
        }

        /// Opens a folder in this one. A link in its place is refused, because it could lead to the
        /// files of another installation.
        pub fn folder(&self, name: &str) -> io::Result<OpenFolder> {
            open_in(&self.open, name, libc::O_RDONLY | libc::O_DIRECTORY).map(OpenFolder)
        }

        pub fn folder_or_create(&self, name: &str) -> io::Result<OpenFolder> {
            let entry = CString::new(name)?;
            // SAFETY: the entry lives through the call.
            match checked(unsafe { libc::mkdirat(self.open.as_raw_fd(), entry.as_ptr(), 0o777) }) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
                _ => self.folder(name),
            }
        }

        /// Whether the path of this name leads to the plain file that is in the open folder. The file
        /// is not opened: to close it again would end the locks that SQLite has on it.
        pub fn holds(&self, name: &str) -> io::Result<bool> {
            let by_path = std::fs::symlink_metadata(self.path.join(name))?;
            let own = look(&self.open, &CString::new(name)?)?;
            Ok(by_path.is_file() && (own.st_dev as u64, own.st_ino as u64) == (by_path.dev(), by_path.ino()))
        }
    }
}

/// Here everything goes by the path. It can come to lead to another installation at any moment, so
/// nothing is removed.
#[cfg(not(unix))]
impl OpenFolder {
    pub fn create(&self, name: &str) -> io::Result<File> {
        crate::private_file::create_new(&self.0.join(name))
    }

    pub fn open(&self, name: &str) -> io::Result<File> {
        File::open(self.0.join(name))
    }

    pub fn remove(&self, name: &str) -> io::Result<()> {
        std::fs::symlink_metadata(self.0.join(name))?;
        Err(io::Error::other("the app has no safe way to delete it on this system"))
    }
}

#[cfg(not(unix))]
impl DataFolder {
    pub fn folder(&self, name: &str) -> io::Result<OpenFolder> {
        let folder = self.path.join(name);
        let is_folder = std::fs::symlink_metadata(&folder)?.is_dir();
        is_folder.then_some(OpenFolder(folder)).ok_or(io::ErrorKind::NotADirectory.into())
    }

    pub fn folder_or_create(&self, name: &str) -> io::Result<OpenFolder> {
        std::fs::create_dir_all(self.path.join(name))?;
        self.folder(name)
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self { path: path.into() })
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Self::open(&self.path)
    }

    pub fn open_or_create(&self, name: &str) -> io::Result<File> {
        File::options().create(true).truncate(false).write(true).open(self.path.join(name))
    }

    pub fn holds(&self, name: &str) -> io::Result<bool> {
        Ok(std::fs::symlink_metadata(self.path.join(name))?.is_file())
    }
}
