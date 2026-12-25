// SPDX-License-Identifier: GPL-3.0-or-later

//! The outbox: the notes that the operator's Claude writes, and `push`, which
//! sends them to the server.
//!
//! # Why this exists
//!
//! At the end of a session, the operator's Claude writes one note into
//! `~/.brainmaker/outbox/`. The admin collects the notes from the server. The
//! name on a note comes from the server, from the credential that sent it, so
//! nothing here names the operator: the server answers that through `whoami`,
//! and this module writes the answer to the `operator` file for Claude to read.
//!
//! # A new trust boundary
//!
//! Push is the first path from the disk to the network. A symbolic link in the
//! outbox could otherwise send any file the user can read. So push sends only a
//! regular file, never through a link, with a name that matches the note rule,
//! at most [`crate::config::MAX_NOTE_BYTES`], in UTF-8, with a frontmatter that passes the
//! same rules the server applies. A file that changed in the last 60 seconds
//! waits for the next run, so a note that Claude is still writing never leaves
//! half written.
//!
//! # What happens to a file
//!
//! | Answer | The file |
//! |---|---|
//! | 201 or 200 | moves to `sent/<YYYY-MM>/`, the month the server received it, if unchanged on disk |
//! | 400 or 413, or a broken rule here | moves to `rejected/`, beside `<name>.reason.txt`, if unchanged on disk |
//! | changed while read or sent | stays in `outbox/` and waits for the next run |
//! | anything else, or no answer | stays, and the run stops |
//!
//! If one file cannot be moved out of `outbox/`, `push` records the first file
//! error and goes on with the remaining notes. A run holds `.outbox.lock`, so
//! two runs never send one note twice at once, and the server answers a note it
//! already holds as a duplicate, so a run that was stopped half way loses
//! nothing.

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::config::Config;
use crate::files::{FileContext, FileError};
use crate::remote::{self, RemoteError};

mod counts;
mod note;
mod operator;
mod push;

#[cfg(test)]
mod fixtures;

pub use counts::{counts, counts_in, ignored_count, rejected_notes, report_headers, sent_count};
pub use note::{MAX_SLUG_LEN, Rule, hides_a_line, validate_name};
pub use operator::{MAX_NAME_LEN, read_operator, update_operator};
#[cfg(test)]
pub use push::Rejected;
pub use push::{Fault, Pushed, SETTLE_TIME, fault, push, read_push_state};

/// Why the outbox could not do its work.
#[derive(Debug, Error)]
pub enum OutboxError {
    #[error(transparent)]
    Remote(#[from] RemoteError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error(
        "the server names the operator {:?}, which is not 1 to {} \
         lowercase letters, digits, and '-'",
        remote::printable(name),
        operator::MAX_NAME_LEN
    )]
    OperatorName { name: String },
    #[error("cannot serialize the push state")]
    PushState(#[source] serde_json::Error),
    #[error("a rejected note has no file name")]
    NoFileName,
}

/// The values `kind` may take.
pub const KINDS: [&str; 4] = ["fact", "decision", "anomaly", "question"];

/// True when `value` is 1 to `max` lowercase ASCII letters, digits, and `-`,
/// starting with a letter or a digit.
fn is_slug(value: &str, max: usize) -> bool {
    let mut chars = value.chars();
    value.len() <= max
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Creates `outbox/` with mode `0700` when it is missing.
///
/// `sync` calls this too, because a Mac that linked before the outbox existed
/// never runs `link` again.
pub fn ensure_dir(config: &Config) -> Result<(), FileError> {
    let dir = config.outbox_dir();
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).at("create the directory", &dir)
}

/// The temporary file that [`write_atomic`] renames over `path`.
pub fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Writes a file through a temporary file and a rename, so that a crash never
/// leaves half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), FileError> {
    let temp = temporary_path(path);
    fs::write(&temp, bytes).at("write", &temp)?;
    fs::rename(&temp, path).between("rename", &temp, path)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;
    #[cfg(unix)]
    use crate::testutil::temp_dir;

    #[cfg(unix)]
    #[test]
    fn the_outbox_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("outbox-mode");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        ensure_dir(&config).unwrap();
        let mode = fs::metadata(config.outbox_dir())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        fs::remove_dir_all(&dir).unwrap();
    }
}
