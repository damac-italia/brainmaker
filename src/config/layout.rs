// SPDX-License-Identifier: GPL-3.0-or-later

//! The root, and every path under it.

use std::path::{Path, PathBuf};

use thiserror::Error;

/// A root that cannot be located.
#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("cannot locate the home directory")]
    NoHome,
    #[error("cannot make {} an absolute path", path.display())]
    NotAbsolute {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Where brainmaker keeps its files: the root, and every path under it.
///
/// `Config` answers each of its paths through this. `uninstall` builds a
/// layout from the root alone, because it must run where the settings no
/// longer load.
#[derive(Debug, Clone)]
pub struct Layout {
    pub(super) root: PathBuf,
}

impl Layout {
    /// The layout under `dir`, made absolute, or under `~/.brainmaker` when
    /// `dir` is `None`.
    pub fn resolve(dir: Option<&Path>) -> Result<Self, LayoutError> {
        let root = match dir {
            Some(path) => absolute(path)?,
            None => std::env::home_dir()
                .ok_or(LayoutError::NoHome)?
                .join(".brainmaker"),
        };
        Ok(Self { root })
    }

    /// Root directory that holds the content, the state file, and the
    /// temporary directories.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory that holds the extracted content.
    pub fn content_dir(&self) -> PathBuf {
        self.root.join("content")
    }

    /// File that records the installed hash.
    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// File that holds the sealed settings.
    pub fn store_path(&self) -> PathBuf {
        self.root.join("confidential").join("config.enc")
    }

    /// Directory that receives a fresh extraction before the swap.
    pub fn staging_dir(&self) -> PathBuf {
        self.root.join(".staging")
    }

    /// Directory that holds the previous content between the swap and the
    /// delete.
    pub fn trash_dir(&self) -> PathBuf {
        self.root.join(".trash")
    }

    /// File that receives the downloaded archive.
    pub fn download_file(&self) -> PathBuf {
        self.root.join(".download.zip")
    }

    /// File that one run locks while it installs content.
    pub fn lock_file(&self) -> PathBuf {
        self.root.join(".lock")
    }

    /// File that one run locks while it replaces the program.
    ///
    /// A second file, so that a long content download does not hold back a
    /// software update, and the reverse.
    pub fn update_lock_file(&self) -> PathBuf {
        self.root.join(".update.lock")
    }

    /// Directory where the operator's Claude writes the notes that push sends.
    pub fn outbox_dir(&self) -> PathBuf {
        self.root.join("outbox")
    }

    /// Directory that holds each sent note, under the month the server
    /// received it.
    pub fn sent_dir(&self) -> PathBuf {
        self.outbox_dir().join("sent")
    }

    /// Directory that holds each note that broke a rule, beside its reason.
    pub fn rejected_dir(&self) -> PathBuf {
        self.outbox_dir().join("rejected")
    }

    /// File that one run locks while it pushes notes.
    ///
    /// A third file, so that a push never waits for an install, and the
    /// reverse.
    pub fn outbox_lock_file(&self) -> PathBuf {
        self.root.join(".outbox.lock")
    }

    /// File that records the last push that sent a note.
    pub fn push_state_file(&self) -> PathBuf {
        self.root.join("push.json")
    }

    /// File that holds the operator name that the server gives this client.
    pub fn operator_file(&self) -> PathBuf {
        self.root.join("operator")
    }

    /// File that one admin command locks while it collects notes.
    pub fn admin_lock_file(&self) -> PathBuf {
        self.root.join(".admin.lock")
    }

    /// File that holds the run log: one line for each thing that a run did.
    pub fn run_log_file(&self) -> PathBuf {
        self.root.join("diagnostics.jsonl")
    }

    /// File that records the last diagnostic report, and the last line of the
    /// run log that the server holds.
    pub fn report_record_file(&self) -> PathBuf {
        self.root.join("diagnostics.json")
    }

    /// File that one run locks while it sends the diagnostic report.
    pub fn report_lock_file(&self) -> PathBuf {
        self.root.join(".diagnostics.lock")
    }

    /// File that each `sync` shares until the files that `session-context`
    /// reads are current.
    pub fn session_lock_file(&self) -> PathBuf {
        self.root.join(".session.lock")
    }

    /// File that holds the removal key of the admin, when `--key` names no
    /// other one. Only the admin's machine has it, and no command writes it:
    /// `uninstall` therefore leaves it, with the root that holds it.
    pub fn removal_key_file(&self) -> PathBuf {
        self.root.join("removal-signing.key")
    }
}

/// Makes a `--dir` path absolute.
///
/// Every path this module derives from the root ends up somewhere that outlives
/// the working directory: the skill links under `~/.claude/skills`, and the
/// `--dir` in the `SessionStart` hook. A relative root would put a relative
/// path into both, and both would then break from any other directory.
fn absolute(path: &Path) -> Result<PathBuf, LayoutError> {
    std::path::absolute(path).map_err(|source| LayoutError::NotAbsolute {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_root_becomes_absolute() {
        let root = absolute(Path::new("some/root")).unwrap();
        assert!(root.is_absolute(), "got {}", root.display());
        assert!(root.ends_with("some/root"), "got {}", root.display());
        // An absolute root is kept as it is. "/tmp/root" is not absolute on
        // Windows, which wants a drive, so the temporary directory stands in.
        let fixed = std::env::temp_dir().join("root");
        assert_eq!(absolute(&fixed).unwrap(), fixed);
    }

    #[test]
    fn the_layout_defaults_to_the_brainmaker_directory_in_home() {
        let layout = Layout::resolve(None).unwrap();
        assert!(layout.root().is_absolute(), "got {:?}", layout.root());
        assert!(layout.root().ends_with(".brainmaker"), "got {layout:?}");

        let named = Layout::resolve(Some(Path::new("some/root"))).unwrap();
        assert!(named.root().is_absolute(), "got {named:?}");
        assert_eq!(named.content_dir(), named.root().join("content"));
        assert!(named.store_path().ends_with("confidential/config.enc"));
    }
}
