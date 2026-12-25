// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of brainmaker. Each one runs its module and prints the result.
//!
//! Only `src/commands/output.rs` writes to standard output and standard error.
//! `src/main.rs` and the files below `src/commands/` call it.

mod admin;
#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod output;
mod push;
mod self_update;
mod status;
mod sync;
mod uninstall;

use std::io;

use thiserror::Error;

use crate::admin::AdminError;
use crate::cli::Args;
use crate::config::{Config, ConfigError, LayoutError};
use crate::diagnostics;
use crate::link::LinkError;
use crate::outbox::OutboxError;
use crate::removal::{RemovalError, SignerError};
use crate::schedule::{self, ScheduleError};
use crate::selfupdate::UpdateError;
use crate::sync::SyncError;
use crate::uninstall::UninstallError;

pub(crate) use admin::{
    admin_diagnose, admin_pull_outbox, admin_retire, admin_status, admin_syncs,
};
pub(crate) use push::push;
pub(crate) use self_update::self_update;
pub(crate) use status::status;
pub(crate) use sync::sync_command;
pub(crate) use uninstall::uninstall;

/// Why a command failed.
#[derive(Debug, Error)]
pub(crate) enum CommandError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error(transparent)]
    Removal(#[from] RemovalError),
    #[error(transparent)]
    Outbox(#[from] OutboxError),
    /// The push stopped with notes still waiting, for this reason.
    #[error("{reason}")]
    PushStopped { reason: String },
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Schedule(#[from] ScheduleError),
    #[error(transparent)]
    Update(#[from] UpdateError),
    #[error(transparent)]
    Uninstall(#[from] UninstallError),
    #[error(transparent)]
    Admin(#[from] AdminError),
    #[error(transparent)]
    Signer(#[from] SignerError),
    #[error("admin pull-outbox needs the directory to write the notes into")]
    NoDirectory,
    #[error("{count} note(s) could not be written, and stay on the server for the next run")]
    NotesNotWritten { count: usize },
    #[error("admin {command} needs an operator, or --client <CLIENT-ID>")]
    NoSelector { command: &'static str },
    #[error(
        "uninstall asks before it removes anything, and stdin is not a terminal; \
         pass --yes to remove without asking"
    )]
    UninstallNeedsYes,
    #[error(
        "admin retire asks before it stores a removal order, and stdin is not a \
         terminal; pass --yes to store without asking"
    )]
    RetireNeedsYes,
    #[error(
        "the removal order of {} was stored without --remove-outbox, and a client gets no \
         second order; its outbox stays on that machine",
        clients.join(", ")
    )]
    OutboxStays { clients: Vec<String> },
    #[error("cannot write to standard output")]
    Output(#[source] io::Error),
    #[error("cannot print the question")]
    Question(#[source] io::Error),
    #[error("cannot read the answer")]
    Answer(#[source] io::Error),
    #[error(transparent)]
    Json(serde_json::Error),
}

/// Where this run writes or removes the `LaunchAgent`, if anywhere.
pub(crate) fn agents(args: &Args) -> Result<Option<schedule::Agents>, ScheduleError> {
    schedule::Agents::resolve(args.agent_dir.as_deref(), args.claude_dir.is_some())
}

/// The two lines that a command with one outcome can leave in the run log.
pub(crate) struct Recorded {
    command: diagnostics::Command,
    done: diagnostics::Code,
    failed: diagnostics::Code,
}

impl Recorded {
    pub(crate) const LINK: Self = Self {
        command: diagnostics::Command::Link,
        done: diagnostics::Code::LinkDone,
        failed: diagnostics::Code::LinkFailed,
    };
    pub(crate) const UNLINK: Self = Self {
        command: diagnostics::Command::Unlink,
        done: diagnostics::Code::UnlinkDone,
        failed: diagnostics::Code::UnlinkFailed,
    };
}

/// Writes one line to the run log for a command that worked or failed.
///
/// A command that worked changed what the report says of this machine, so the
/// next report is due 90 seconds later, whatever the interval says.
pub(crate) fn record<T>(config: &Config, lines: &Recorded, result: &Result<T, LinkError>) {
    let mut run = diagnostics::Run::new(lines.command);
    match result {
        Ok(_) => {
            run.did(lines.done);
            diagnostics::make_due(config);
        }
        Err(error) => run.failed(lines.failed, error),
    }
    run.save(config);
}
