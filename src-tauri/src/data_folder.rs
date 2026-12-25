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
    /// The lock that the app holds in it: the name, the disk and the number of the file.
    #[cfg(unix)]
    lock: Option<(&'static str, u64, u64)>,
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

    fn unless_gone(is_it: io::Result<bool>) -> io::Result<bool> {
        match is_it {
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(false),
            is_it => is_it,
        }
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
            Ok(Self { path, given, open, lock: None })
        }

        /// From now on the folder is in its place only as long as this file has this name in it.
        pub fn is_locked_by(&mut self, name: &'static str, file: &File) -> io::Result<()> {
            let file = file.metadata()?;
            self.lock = Some((name, file.dev(), file.ino()));
            Ok(())
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self { path: self.path.clone(), given: self.given.clone(), open: self.open.try_clone()?, lock: self.lock })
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

        /// The name of the file at a stored path, if that is byte for byte the path of a file directly in
        /// this folder of the open one. As a `Path` it would also be equal with a slash or a dot too many.
        pub fn own_name<'a>(&self, folder: &str, stored: &'a Path) -> Option<&'a str> {
            let (_, name) = stored.to_str()?.rsplit_once('/')?;
            let is_own = |own: &PathBuf| own.join(folder).join(name).as_os_str() == stored.as_os_str();
            (!matches!(name, "" | "." | "..") && (is_own(&self.path) || is_own(&self.given))).then_some(name)
        }

        /// Removes the own file at a stored path. The path itself is not followed, because it can come to
        /// lead to another installation.
        pub fn remove(&self, folder: &str, stored: &Path) -> io::Result<()> {
            match self.own_name(folder, stored) {
                Some(name) => self.folder(folder)?.remove(name),
                None => Err(io::Error::other("the path is not one that this app gives its files")),
            }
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

        /// Whether both paths, the real one and the one that was given, still lead to the open folder, and
        /// the lock is still in it. Without that file another copy of the app would make a new one.
        #[allow(clippy::unnecessary_cast)] // The numbers have other types on other systems.
        pub fn is_in_place(&self) -> io::Result<bool> {
            let own = self.open.metadata()?;
            for path in [&self.path, &self.given] {
                if !unless_gone(std::fs::metadata(path).map(|now| (now.dev(), now.ino()) == (own.dev(), own.ino())))? {
                    return Ok(false);
                }
            }
            let Some((name, disk, number)) = self.lock else { return Ok(true) };
            let now = look(&self.open, &CString::new(name)?, libc::AT_SYMLINK_NOFOLLOW);
            unless_gone(now.map(|now| (now.st_dev as u64, now.st_ino as u64) == (disk, number)))
        }

        /// Whether the file at this path is the one that has this name in the open folder. It is not
        /// opened: to close it again would end the locks that SQLite has on it.
        #[allow(clippy::unnecessary_cast)] // The numbers have other types on other systems.
        pub fn has(&self, name: &str, path: &Path) -> io::Result<bool> {
            unless_gone(std::fs::metadata(path).and_then(|now| {
                let own = look(&self.open, &CString::new(name)?, 0)?;
                Ok((now.dev(), now.ino()) == (own.st_dev as u64, own.st_ino as u64))
            }))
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

    pub fn own_name<'a>(&self, _folder: &str, _stored: &'a Path) -> Option<&'a str> {
        None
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

    pub fn is_locked_by(&mut self, _name: &'static str, _file: &File) -> io::Result<()> {
        Ok(())
    }

    pub fn is_in_place(&self) -> io::Result<bool> {
        Ok(true)
    }

    pub fn has(&self, _name: &str, _path: &Path) -> io::Result<bool> {
        Ok(true)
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
