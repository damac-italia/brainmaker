// SPDX-License-Identifier: GPL-3.0-or-later

//! The error of a step on the file system.
//!
//! Most modules read, write or move files, and the text of such a failure has
//! one form: what the program could not do, and the path. Each module wraps
//! this error in its own one, so a caller still matches the module's failure.
//!
//! The helpers that put a file or a directory on the disk are here too.

use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// A step on the file system that failed. It prints without the error of the
/// system, which is its source.
#[derive(Debug, Error)]
pub enum FileError {
    /// The step works on one path.
    #[error("cannot {step} {}", path.display())]
    At {
        /// What the step does, as the words between `cannot` and the path.
        step: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// The step takes a file or a directory from one path to another.
    #[error("cannot {step} {} to {}", from.display(), to.display())]
    Between {
        step: &'static str,
        from: PathBuf,
        to: PathBuf,
        source: io::Error,
    },
}

/// Names the step and the path in the error of a file operation.
pub trait FileContext<T> {
    /// The error then prints as `cannot <step> <path>`.
    ///
    /// # Errors
    ///
    /// Returns [`FileError::At`] when the operation failed.
    fn at(self, step: &'static str, path: &Path) -> Result<T, FileError>;

    /// The error then prints as `cannot <step> <from> to <to>`.
    ///
    /// # Errors
    ///
    /// Returns [`FileError::Between`] when the operation failed.
    fn between(self, step: &'static str, from: &Path, to: &Path) -> Result<T, FileError>;
}

impl<T> FileContext<T> for io::Result<T> {
    fn at(self, step: &'static str, path: &Path) -> Result<T, FileError> {
        self.map_err(|source| FileError::At {
            step,
            path: path.to_path_buf(),
            source,
        })
    }

    fn between(self, step: &'static str, from: &Path, to: &Path) -> Result<T, FileError> {
        self.map_err(|source| FileError::Between {
            step,
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        })
    }
}

/// Puts the bytes of `path` on the disk, so that a rename that follows never
/// shows an empty or a partial file after a power loss.
///
/// # Errors
///
/// Returns [`FileError::At`] when the file cannot be opened or flushed.
pub fn flush(path: &Path) -> Result<(), FileError> {
    // Windows flushes only a handle that may write.
    OpenOptions::new()
        .read(true)
        .write(cfg!(windows))
        .open(path)
        .and_then(|file| file.sync_all())
        .at("flush", path)
}

/// Puts the names in the directory `path` on the disk, so that a rename in it
/// survives a power loss. A file system that cannot flush a directory is no
/// error.
///
/// # Errors
///
/// Returns [`FileError::At`] when the directory cannot be opened or flushed.
#[cfg(unix)]
pub fn flush_directory(path: &Path) -> Result<(), FileError> {
    use io::ErrorKind::{InvalidInput, Unsupported};

    let directory = std::fs::File::open(path).at("flush", path)?;
    match directory.sync_all() {
        Err(error) if !matches!(error.kind(), Unsupported | InvalidInput) => {
            Err(error).at("flush", path)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cause::chain;
    use crate::testutil::temp_dir;

    #[test]
    fn a_flush_keeps_the_file_and_names_a_missing_path() {
        let dir = temp_dir("flush");
        let file = dir.join("a");
        std::fs::write(&file, "text").unwrap();
        flush(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "text");

        let missing = dir.join("missing");
        let shown = chain(&flush(&missing).unwrap_err());
        assert!(
            shown.starts_with(&format!("cannot flush {}: ", missing.display())),
            "got {shown}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_flush_of_a_directory_names_a_missing_path() {
        let dir = temp_dir("flush-directory");
        flush_directory(&dir).unwrap();

        let missing = dir.join("missing");
        let shown = chain(&flush_directory(&missing).unwrap_err());
        assert!(
            shown.starts_with(&format!("cannot flush {}: ", missing.display())),
            "got {shown}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_step_names_what_it_did_and_the_path() {
        let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
        let error = Err::<(), _>(refused())
            .at("read", Path::new("a"))
            .unwrap_err();
        assert_eq!(error.to_string(), "cannot read a");
        assert_eq!(chain(&error), "cannot read a: permission denied");

        let error = Err::<(), _>(refused())
            .between("move", Path::new("a"), Path::new("b"))
            .unwrap_err();
        assert_eq!(chain(&error), "cannot move a to b: permission denied");
    }
}
