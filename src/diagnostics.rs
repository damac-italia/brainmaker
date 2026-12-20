// SPDX-License-Identifier: GPL-3.0-or-later

//! The diagnostic report: what this machine tells the server about itself, so
//! that the admin can see why a client does not do what it should.
//!
//! # Why this exists
//!
//! A client that syncs and sends no note looks healthy from the server. The
//! causes are all local: no note was written, every note broke a rule, the
//! program is too old, or `link` never connected Claude. Without this module,
//! the admin had to ask the operator to run `status` and `push`, and to send
//! the output.
//!
//! # What a report holds
//!
//! Two things:
//!
//! - The state: the version, the platform, the installed content, which
//!   pieces of the bridge are in `~/.claude`, and how many notes wait, were
//!   rejected, and were sent.
//! - The new lines of the run log. A run of `sync`, `push`, `self-update`,
//!   `link`, or `unlink` writes one line for each thing that it did.
//!
//! Every value is a word from a fixed list, a bounded number, a content hash,
//! or a version of digits and dots. No field holds free text. A report
//! therefore cannot hold a
//! credential, a token, a URL, a path, the name or the text of a note, or an
//! error message, whatever happens on the machine. A failure reaches the log
//! as a [`Code`] and a [`crate::cause::Cause`], and a refused note as a [`crate::outbox::Rule`].
//!
//! # A trust boundary
//!
//! The run log is a file, and a file can be replaced. So the report never
//! sends the bytes of the log. It parses each line into an [`event::Event`], checks
//! every value against the rule that the server applies, and writes the events
//! out again. A line that does not pass is not sent, and a symbolic link in
//! place of the log is not read.
//!
//! # When it goes
//!
//! `sync` sends the report after the outbox steps, with the `sync` token that
//! the run already holds, and at most once in [`report::REPORT_INTERVAL`]. A `link` or
//! an `unlink` that worked cuts the wait to [`report::WAIT_AFTER_LINK`], so a `sync`
//! soon after it reports what it changed. The client decides all of it: the
//! server never asks for a report,
//! and nothing in its answer changes what this program does. A report that
//! fails prints nothing and changes no exit code, and a run that received no
//! `sync` token makes no request at all.

use std::time::{SystemTime, UNIX_EPOCH};

mod event;
#[cfg(test)]
mod fixtures;
mod report;
mod run_log;
mod state;

pub use event::{Agent, Code, Command, word};
pub use report::{Sent, make_due, read_record, send};
pub use run_log::Run;
#[cfg(test)]
pub use state::look_in_this_test;
pub use state::places;

/// Largest count that a report carries. A larger count is sent as this value.
pub const MAX_COUNT: u64 = 100_000;

/// The first second of the year 2000, and the last second of the year 2099,
/// in seconds since the Unix epoch. A time outside them is a clock that is
/// wrong, and it is not sent.
const MIN_TIME: u64 = 946_684_800;
const MAX_TIME: u64 = 4_102_444_799;

/// True for a time that a report may carry.
fn is_time(at_unix: u64) -> bool {
    (MIN_TIME..=MAX_TIME).contains(&at_unix)
}

/// A count as a report carries it: never above [`MAX_COUNT`].
fn bounded(count: usize) -> u64 {
    (count as u64).min(MAX_COUNT)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
