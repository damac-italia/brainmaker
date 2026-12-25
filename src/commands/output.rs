// SPDX-License-Identifier: GPL-3.0-or-later

//! The one place of the program that writes to standard output and standard
//! error.
//!
//! The standard print macros panic when a write fails, and the release build
//! aborts on a panic. A line that nobody can read must not end the run: what
//! the command does matters more than its report. A document that the command
//! exists to produce is different: when the reader cannot take it, the command
//! fails.

use std::fmt::Arguments;
use std::io::{self, Write};

/// Writes one line to standard output. A line that cannot be written is lost,
/// and the run goes on: what the command does matters more than its report.
pub(crate) fn line(text: Arguments<'_>) {
    let _ = writeln!(io::stdout().lock(), "{text}");
}

/// The same, to standard error.
pub(crate) fn notice(text: Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{text}");
}

/// Writes text that is the product of the command: a JSON document, the help,
/// the version, or the context of a session.
///
/// A reader that closed the pipe has read enough, so that is no error.
pub(crate) fn document(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let written = stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush());
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other,
    }
}

/// Writes a question to standard output, with no line end, and flushes it.
///
/// Nobody can answer a question that they cannot read, so every failed write is
/// an error, a closed pipe too.
pub(crate) fn question(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}
