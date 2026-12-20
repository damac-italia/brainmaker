// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of brainmaker. Each one runs its module and prints the result.
//!
//! Only `src/main.rs`, which picks the command, and the files below
//! `src/commands/` print to standard output.

mod admin;
#[cfg(test)]
pub(crate) mod fixtures;
mod push;
mod self_update;
mod status;
mod sync;
mod uninstall;

use anyhow::Result;

use crate::cli::Args;
use crate::config::Config;
use crate::diagnostics;
use crate::schedule;

pub(crate) use admin::{
    admin_diagnose, admin_pull_outbox, admin_retire, admin_status, admin_syncs,
};
pub(crate) use push::push;
pub(crate) use self_update::self_update;
pub(crate) use status::status;
pub(crate) use sync::sync_command;
pub(crate) use uninstall::uninstall;

/// Where this run writes or removes the `LaunchAgent`, if anywhere.
pub(crate) fn agents(args: &Args) -> Result<Option<schedule::Agents>> {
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
pub(crate) fn record<T>(config: &Config, lines: &Recorded, result: &Result<T>) {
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
