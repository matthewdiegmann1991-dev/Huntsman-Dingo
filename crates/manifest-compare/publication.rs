#![forbid(unsafe_code)]

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// A same-directory temporary file published atomically without replacing an
/// existing destination. File data is synced before publication; directory
/// entry crash durability remains filesystem-dependent.
pub(crate) struct NoReplaceFile {
    path: PathBuf,
    file: Option<File>,
}

impl NoReplaceFile {
    pub(crate) fn create(destination: &Path) -> io::Result<Self> {
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !parent.is_dir() {
            return Err(io::Error::other(
                "publication parent directory does not exist",
            ));
        }

        let name = destination
            .file_name()
            .ok_or_else(|| io::Error::other("publication destination has no filename"))?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();

        for attempt in 0..32u8 {
            let mut temporary_name = OsString::from(".");
            temporary_name.push(name);
            temporary_name.push(format!(".{}.{}.{}.tmp", std::process::id(), nonce, attempt));
            let path = parent.join(temporary_name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("create publication temporary file {path:?}: {error}"),
                    ));
                }
            }
        }

        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique publication temporary file",
        ))
    }

    pub(crate) fn file_mut(&mut self) -> io::Result<&mut File> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("publication file is unavailable"))
    }

    /// Syncs file contents and publishes with atomic no-replace semantics.
    /// Linux renameat2(RENAME_NOREPLACE) does not require hard-link permission.
    /// Unsupported filesystems fail closed instead of copying non-atomically.
    pub(crate) fn publish(self, destination: &Path) -> io::Result<()> {
        self.file
            .as_ref()
            .ok_or_else(|| io::Error::other("publication file is unavailable"))?
            .sync_all()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("sync publication temporary file {:?}: {error}", self.path),
                )
            })?;

        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            renameat_with(CWD, &self.path, CWD, destination, RenameFlags::NOREPLACE).map_err(
                |error| {
                    let error = io::Error::from_raw_os_error(error.raw_os_error());
                    io::Error::new(
                        error.kind(),
                        format!(
                            "atomic no-replace publication {:?} -> {:?}: {error}",
                            self.path, destination
                        ),
                    )
                },
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            let _ = destination;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "atomic no-replace publication is not implemented for this platform",
            ))
        }
    }
}

impl Drop for NoReplaceFile {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn fixture_dir(label: &str) -> io::Result<PathBuf> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "huntsman-publication-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        Ok(path)
    }

    #[test]
    fn publishes_without_replacing_existing_destination() -> io::Result<()> {
        let root = fixture_dir("no-replace")?;
        let result = (|| -> io::Result<()> {
            let destination = root.join("report.json");
            fs::write(&destination, b"original")?;

            let mut temporary = NoReplaceFile::create(&destination)?;
            temporary.file_mut()?.write_all(b"replacement")?;
            let temporary_path = temporary.path.clone();

            let error = match temporary.publish(&destination) {
                Ok(()) => return Err(io::Error::other("existing destination was replaced")),
                Err(error) => error,
            };
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&destination)?, b"original");
            assert!(!temporary_path.exists());
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }

    #[test]
    fn failed_publication_does_not_replace_destination_or_leak_temporary_file() -> io::Result<()> {
        let root = fixture_dir("conflict-cleanup")?;
        let result = (|| -> io::Result<()> {
            let destination = root.join("evidence.jsonl");
            fs::write(&destination, b"preserve existing evidence")?;
            let mut temporary = NoReplaceFile::create(&destination)?;
            temporary.file_mut()?.write_all(b"new evidence")?;
            let temporary_path = temporary.path.clone();

            let error = match temporary.publish(&destination) {
                Ok(()) => return Err(io::Error::other("existing evidence was replaced")),
                Err(error) => error,
            };
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&destination)?, b"preserve existing evidence");
            assert!(!temporary_path.exists());
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&root);
        result?;
        cleanup
    }

    #[test]
    fn publishes_complete_file_and_cleans_temporary_link() -> io::Result<()> {
        let root = fixture_dir("publish")?;
        let result = (|| -> io::Result<()> {
            let destination = root.join("history.jsonl");
            let mut temporary = NoReplaceFile::create(&destination)?;
            temporary.file_mut()?.write_all(b"complete evidence\n")?;
            let temporary_path = temporary.path.clone();

            temporary.publish(&destination)?;

            assert_eq!(fs::read(&destination)?, b"complete evidence\n");
            assert!(!temporary_path.exists());
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&root);
        result?;
        cleanup?;
        Ok(())
    }
}
