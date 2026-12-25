//! The data folder of the app, opened once at the start. A path can lead somewhere else later, for
//! example to a copy of the folder. So on macOS and Linux a link to the folder is followed only once, and
//! the app goes to its own files through the open folder. Only SQLite opens the database by its path.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DataFolder {
    /// On macOS and Linux the real path at the start, without links. For rows and messages only there.
    pub path: PathBuf,
    /// The path as it was given. It can be a link, and that can come to lead somewhere else.
    #[cfg(unix)]
    given: PathBuf,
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

    fn plain(name: &str, file: File) -> io::Result<File> {
        if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other(format!("{name} is not a file"))) }
    }

    impl OpenFolder {
        /// Creates a file that only its owner can read. Nothing that is there is ever replaced.
        pub fn create(&self, name: &str) -> io::Result<File> {
            open_in(&self.0, name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600)
        }

        pub fn open(&self, name: &str) -> io::Result<File> {
            plain(name, open_in(&self.0, name, libc::O_RDONLY, 0)?)
        }

        /// Whether a plain file has this name. A link is none.
        fn has_file(&self, name: &str) -> io::Result<bool> {
            Ok(look(&self.0, &CString::new(name)?, libc::AT_SYMLINK_NOFOLLOW)?.st_mode & libc::S_IFMT == libc::S_IFREG)
        }

        /// Removes a plain file. If a link takes its place right after the look, at most the link
        /// itself is removed, and never what it leads to.
        pub fn remove(&self, name: &str) -> io::Result<()> {
            if !self.has_file(name)? {
                return Err(io::Error::other("there is a link, a folder or something else in its place"));
            }
            let name = CString::new(name)?;
            // SAFETY: the folder stays open and the name lives through the call.
            checked(unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) }).map(|_| ())
        }
    }

    impl DataFolder {
        pub fn open(path: &Path) -> io::Result<Self> {
            let given = path.to_path_buf();
            let path = std::fs::canonicalize(path)?;
            let open = File::options().read(true).custom_flags(TO_WORK_IN | libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&path)?;
            Ok(Self { path, given, open })
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self { path: self.path.clone(), given: self.given.clone(), open: self.open.try_clone()? })
        }

        /// Opens a plain file in the folder itself to write to it, and makes it if there is none.
        pub fn open_or_create(&self, name: &str) -> io::Result<File> {
            plain(name, open_in(&self.open, name, libc::O_WRONLY | libc::O_CREAT, 0o666).map_err(|error| self.say_link(name, error))?)
        }

        /// The system's own words for a refused link do not say what to do.
        fn say_link(&self, name: &str, error: io::Error) -> io::Error {
            match look(&self.open, &CString::new(name).unwrap_or_default(), libc::AT_SYMLINK_NOFOLLOW) {
                Ok(found) if found.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                    io::Error::other(format!("{} is a link. The app needs the real file or folder in its place.", self.name_of(name)))
                }
                _ => error,
            }
        }

        /// Opens a folder in this one. A link in its place is refused, because it could lead to the
        /// files of another installation.
        pub fn folder(&self, name: &str) -> io::Result<OpenFolder> {
            open_in(&self.open, name, TO_WORK_IN | libc::O_DIRECTORY, 0).map(OpenFolder).map_err(|error| self.say_link(name, error))
        }

        pub fn folder_or_create(&self, name: &str) -> io::Result<OpenFolder> {
            let entry = CString::new(name)?;
            // SAFETY: the entry lives through the call.
            match checked(unsafe { libc::mkdirat(self.open.as_raw_fd(), entry.as_ptr(), 0o777) }) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
                _ => self.folder(name),
            }
        }

        /// Removes the file at a stored path, if that is byte for byte the path of a file directly in this
        /// folder of the open one. As a `Path` it would also be equal with a slash or a dot too many. The
        /// path itself is not followed, because it can come to lead to another installation.
        pub fn remove(&self, folder: &str, stored: &Path) -> io::Result<()> {
            let name = stored.to_str().and_then(|stored| stored.rsplit_once('/')).map_or("", |(_, name)| name);
            let is_own = |own: &PathBuf| own.join(folder).join(name).as_os_str() == stored.as_os_str();
            if matches!(name, "" | "." | "..") || !(is_own(&self.path) || is_own(&self.given)) {
                return Err(io::Error::other("the path is not one that this app gives its files"));
            }
            self.folder(folder)?.remove(name)
        }

        /// Where a plain file with the name of the stored one is, if it is in this folder of the open one
        /// and the stored path does not lead there. That does not make it the same file.
        pub fn with_same_name(&self, folder: &str, stored: &Path) -> Option<String> {
            let name = stored.file_name()?.to_str()?;
            if !self.folder(folder).and_then(|open| open.has_file(name)).unwrap_or(false) {
                return None;
            }
            let Some(here) = self.path_now().map(|path| path.join(folder)) else { return Some("the data folder of this app".into()) };
            (here.join(name).as_os_str() != stored.as_os_str()).then(|| here.display().to_string())
        }

        /// The path, if it still leads to the open folder.
        fn path_now(&self) -> Option<&Path> {
            let (now, own) = (std::fs::metadata(&self.path).ok()?, self.open.metadata().ok()?);
            ((now.dev(), now.ino()) == (own.dev(), own.ino())).then_some(&self.path)
        }

        /// What to call something in the open folder in a message.
        pub fn name_of(&self, inside: &str) -> String {
            match self.path_now() {
                Some(path) => path.join(inside).display().to_string(),
                None => format!("{inside} in the data folder of this app"),
            }
        }
    }
}

/// Here everything goes by the path, which can come to lead to another installation.
#[cfg(not(unix))]
impl OpenFolder {
    pub fn create(&self, name: &str) -> io::Result<File> {
        File::options().read(true).write(true).create_new(true).open(self.0.join(name))
    }

    pub fn open(&self, name: &str) -> io::Result<File> {
        File::open(self.0.join(name))
    }

    pub fn remove(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.0.join(name))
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

    pub fn remove(&self, _folder: &str, stored: &Path) -> io::Result<()> {
        std::fs::remove_file(stored)
    }

    pub fn with_same_name(&self, _folder: &str, _stored: &Path) -> Option<String> {
        None
    }

    pub fn name_of(&self, inside: &str) -> String {
        self.path.join(inside).display().to_string()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_message_names_the_path_only_as_long_as_it_leads_to_the_open_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("data");
        std::fs::create_dir(&path).unwrap();
        let folder = DataFolder::open(&path).unwrap();
        folder.folder_or_create("documents").unwrap().create("lease.pdf").unwrap();
        let old = Path::new("/old/documents/lease.pdf");
        let documents = path.join("documents").display().to_string();
        assert_eq!((folder.with_same_name("documents", old), folder.name_of("documents")), (Some(documents.clone()), documents));
        for is_exchanged in [false, true] {
            match is_exchanged {
                false => std::fs::rename(&path, dir.path().join("away")).unwrap(),
                true => std::fs::create_dir(&path).unwrap(),
            }
            assert_eq!(folder.with_same_name("documents", old).unwrap(), "the data folder of this app");
            assert_eq!(folder.name_of("documents"), "documents in the data folder of this app");
        }
    }

    #[test]
    fn a_link_or_a_folder_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let docs = DataFolder::open(dir.path()).unwrap().folder_or_create("documents").unwrap();
        let path = dir.path().join("documents");
        docs.create("file").unwrap();
        std::fs::create_dir(path.join("folder")).unwrap();
        symlink(path.join("file"), path.join("link")).unwrap();
        for name in ["folder", "link"] {
            assert!(docs.remove(name).unwrap_err().to_string().contains("in its place"), "{name}");
            assert!(path.join(name).symlink_metadata().is_ok(), "{name}");
            assert!(docs.open(name).is_err(), "{name}");
        }
        docs.remove("file").unwrap();
        assert!(!path.join("file").exists());
    }
}
