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
            plain(name, open_in(&self.open, name, libc::O_RDWR | libc::O_CREAT).map_err(|error| self.say_link(name, error))?)
        }

        /// The system's own words for a refused link do not say what to do.
        fn say_link(&self, name: &str, error: io::Error) -> io::Error {
            match look(&self.open, &CString::new(name).unwrap_or_default()) {
                Ok(found) if found.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                    io::Error::other(format!("{} is a link. The app needs the real file or folder in its place.", self.path.join(name).display()))
                }
                _ => error,
            }
        }

        /// Opens a folder in this one. A link in its place is refused, because it could lead to the
        /// files of another installation.
        pub fn folder(&self, name: &str) -> io::Result<OpenFolder> {
            open_in(&self.open, name, libc::O_RDONLY | libc::O_DIRECTORY).map(OpenFolder).map_err(|error| self.say_link(name, error))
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
        #[allow(clippy::unnecessary_cast)] // The numbers have other types on other systems.
        pub fn holds(&self, name: &str) -> io::Result<bool> {
            let looks = std::fs::symlink_metadata(self.path.join(name)).and_then(|by_path| Ok((by_path, look(&self.open, &CString::new(name)?)?)));
            match looks {
                Ok((by_path, own)) => Ok(by_path.is_file() && (own.st_dev as u64, own.st_ino as u64) == (by_path.dev(), by_path.ino())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(error),
            }
        }

        /// Whether this process has the file open that has this name in the open folder. SQLite does not
        /// say which files it has opened besides the database.
        pub fn has_open(&self, name: &str) -> io::Result<bool> {
            let own = match look(&self.open, &CString::new(name)?) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                own => own?,
            };
            // Both systems list the open files of the process that asks there, by number.
            for entry in std::fs::read_dir("/dev/fd")? {
                let Some(number) = entry?.file_name().to_str().and_then(|name| name.parse::<libc::c_int>().ok()) else { continue };
                // SAFETY: all-zero is a valid `stat`. A number that is closed by now gives an error.
                let mut found: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe { libc::fstat(number, &mut found) } == 0 && (found.st_dev, found.st_ino) == (own.st_dev, own.st_ino) {
                    return Ok(true);
                }
            }
            Ok(false)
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

    pub fn has_open(&self, _name: &str) -> io::Result<bool> {
        Ok(true)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_file_counts_as_open_only_while_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let folder = DataFolder::open(dir.path()).unwrap();
        let file = folder.open_or_create("file").unwrap();
        folder.open_or_create("other").unwrap();
        assert!(folder.has_open("file").unwrap());
        assert!(!folder.has_open("other").unwrap() && !folder.has_open("nothing").unwrap());
        drop(file);
        assert!(!folder.has_open("file").unwrap());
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

    #[test]
    fn only_a_plain_file_that_its_path_leads_to_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let folder = DataFolder::open(&real).unwrap();
        folder.open_or_create("file").unwrap();
        std::fs::create_dir(real.join("folder")).unwrap();
        symlink(real.join("file"), real.join("link")).unwrap();
        for (name, held) in [("file", true), ("folder", false), ("link", false), ("nothing", false)] {
            assert_eq!(folder.holds(name).unwrap(), held, "{name}");
        }
        let error = folder.open_or_create("link").unwrap_err().to_string();
        assert!(error.contains("link is a link"), "{error}");
        // The path leads to nothing, and then to another folder with a file of that name.
        std::fs::rename(&real, dir.path().join("away")).unwrap();
        assert!(!folder.holds("file").unwrap());
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("file"), "").unwrap();
        assert!(!folder.holds("file").unwrap());
    }
}
