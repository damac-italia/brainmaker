// SPDX-License-Identifier: GPL-3.0-or-later

//! The admin commands: collect the notes, read the fleet, read the sync log
//! of the fleet, and read what each client reports about itself.
//!
//! # Who runs them
//!
//! The admin, on an install like everyone else's, in `~/.brainmaker`. `link`
//! connects nothing to Claude there, because the credential reads the outbox
//! and sends no notes; see [`crate::link`]. Every command asks the issuer for a
//! token with the scope `outbox:read`. The server decides what that token may
//! read, so these commands grant nothing by themselves.
//!
//! # What they print
//!
//! The client IDs that the server reports. The admin needs them to tell two
//! machines of one operator apart, and `syncs --client` takes one. A client ID
//! alone authenticates nothing. No command prints the credential of the
//! machine it runs on.
//!
//! # Why a client sends no note
//!
//! `diagnose` answers that from the admin's machine. It joins what the server
//! saw of a client with the report that the client sends about itself, and
//! names the cause in a line that starts with `finding`. The client decides
//! what it reports, and sends it with its sync: see [`crate::diagnostics`].
//!
//! # Times
//!
//! The server sends every time in its report time zone, with the offset, such
//! as `2026-09-29T21:00:00+02:00`. These commands check that shape, and print
//! and write each time as the server sent it. They compare two times through
//! the instant that each time and its offset name, so the repeated hour of the
//! autumn clock change stays in order.

mod diagnose;
mod diagnosis_lines;
mod findings;
#[cfg(test)]
mod fixtures;
mod fleet;
mod pull_outbox;
mod removal_view;
mod retire;
mod rules;
mod status;
mod syncs;

pub use diagnose::diagnose;
pub use diagnosis_lines::diagnosis_lines;
pub use fleet::{Selector, fleet};
pub use pull_outbox::pull_outbox;
pub use retire::{retire, retire_plan, retire_question};
pub use status::{status_lines, team_state};
pub use syncs::{sync_line, syncs};

use crate::auth;

/// Largest fleet view or sync log read.
const MAX_REPORT_BYTES: u64 = 4 * 1024 * 1024;

/// Turns an `invalid_scope` answer into the error that names the setting.
fn with_scope_hint(error: anyhow::Error) -> anyhow::Error {
    if auth::is_invalid_scope(&error) {
        return anyhow::anyhow!(
            "this credential cannot read the outbox: the issuer does not grant it the scope {}",
            auth::SCOPE_OUTBOX_READ
        );
    }
    error
}
