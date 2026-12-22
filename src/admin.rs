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

use std::path::PathBuf;

use thiserror::Error;

use crate::auth;
use crate::config::InvalidHash;
use crate::files::FileError;
use crate::remote::{self, RemoteError};
use crate::removal::SignerError;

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

/// Largest fleet view or sync log read.
const MAX_REPORT_BYTES: u64 = 4 * 1024 * 1024;

/// Why an admin command stopped. A value that the server sent prints without
/// its control characters.
#[derive(Debug, Error)]
pub enum AdminError {
    #[error(transparent)]
    Remote(RemoteError),
    #[error(
        "this credential cannot read the outbox: the issuer does not grant it the scope {}",
        auth::SCOPE_OUTBOX_READ
    )]
    NoReadScope,
    /// The request for the diagnostics of a client answered 404.
    #[error(
        "the server has no diagnostics for this client; a server older than the \
         diagnostics route answers 404 too"
    )]
    NoDiagnostics(#[source] RemoteError),
    /// The request that stores a removal order answered 404.
    #[error(
        "the server did not take the removal order; a server older than the removal order \
         answers 404 too"
    )]
    OrderNotTaken(#[source] RemoteError),
    #[error("{url} stored no removal order")]
    OrderNotStored { url: String },
    #[error("cannot write the removal order")]
    Order(#[source] serde_json::Error),
    #[error(transparent)]
    Signer(#[from] SignerError),
    #[error("the server answered with the {what} of another client than {client_id}")]
    OtherClient {
        what: &'static str,
        client_id: String,
    },
    #[error("the server knows no client with the ID {client_id}")]
    UnknownClient { client_id: String },
    #[error("the server registers no client to {operator}")]
    NoClientOf { operator: String },
    /// `what` names the field that holds the time.
    #[error(
        "the server sent {what} as {:?}, which is not a time such as \
         2026-09-29T21:00:00+02:00",
        remote::printable(value)
    )]
    Time { what: String, value: String },
    #[error(
        "the client ID {:?} is not 3 to {} characters of lowercase letters, \
         digits, '.', '_', and '-'",
        remote::printable(value),
        rules::MAX_CLIENT_ID_LEN
    )]
    ClientId { value: String },
    #[error(
        "the operator {:?} is not 1 to {} lowercase letters, digits, and '-'",
        remote::printable(value),
        rules::MAX_NAME_LEN
    )]
    Operator { value: String },
    #[error(
        "the server sent the version {:?}, which is not a version",
        remote::printable(value)
    )]
    Version { value: String },
    #[error(
        "the server sent the platform {:?}, which is not a platform key",
        remote::printable(value)
    )]
    Platform { value: String },
    #[error(transparent)]
    Hash(#[from] InvalidHash),
    #[error(
        "{} is not a directory; nothing was written. Name the folder that collects the notes.",
        path.display()
    )]
    NotADirectory { path: PathBuf },
    #[error("another admin command holds {}; run this one when it ends", lock.display())]
    Busy { lock: PathBuf },
    #[error(
        "the server offers {count} note(s) again that this run already marked as collected. \
         They are in {}. Run the command again, and ask whoever runs the server when it \
         repeats",
        dir.display()
    )]
    OfferedAgain { count: usize, dir: PathBuf },
    #[error(transparent)]
    File(#[from] FileError),
}

/// Every request of an admin command needs the scope `outbox:read`, so a
/// refused scope names that setting in place of the issuer's answer.
impl From<RemoteError> for AdminError {
    fn from(error: RemoteError) -> Self {
        if error.is_invalid_scope() {
            Self::NoReadScope
        } else {
            Self::Remote(error)
        }
    }
}
