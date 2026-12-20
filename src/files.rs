// SPDX-License-Identifier: GPL-3.0-or-later

//! The error of a step on the file system.
//!
//! Most modules read, write or move files, and the text of such a failure has
//! one form: what the program could not do, and the path. Each module wraps
//! this error in its own one, so a caller still matches the module's failure.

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cause::chain;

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
