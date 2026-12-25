// SPDX-License-Identifier: GPL-3.0-or-later

//! The `uninstall` command: removes brainmaker from this machine.

use std::io::{IsTerminal, Write};

use crate::cli::{Args, Flag};
use crate::config::Layout;
use crate::link;

use super::{CommandError, agents};

/// Removes brainmaker from this machine, once the user says yes.
///
/// The question prints past `--quiet`, because an answer needs its question.
/// With no terminal to ask on, only `--yes` lets the command run.
pub(crate) fn uninstall(args: &Args, log: &dyn Fn(&str)) -> Result<(), CommandError> {
    use crate::uninstall;

    let layout = Layout::resolve(args.dir.as_deref())?;
    let claude = match args.claude_dir.clone() {
        Some(path) => path,
        None => link::claude_dir()?,
    };
    let agents = agents(args)?;

    if !args.has(Flag::Yes) {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return Err(CommandError::UninstallNeedsYes);
        }
        let question = uninstall::question(layout.root(), &claude, agents.as_ref());
        let mut stdout = std::io::stdout().lock();
        write!(stdout, "{question}").map_err(CommandError::Question)?;
        stdout.flush().map_err(CommandError::Question)?;
        let mut answer = String::new();
        stdin.read_line(&mut answer).map_err(CommandError::Answer)?;
        if !uninstall::is_yes(&answer) {
            log("Nothing was removed.");
            return Ok(());
        }
    }

    // The outbox stays: only a removal order can take it.
    uninstall::uninstall(
        &layout,
        &claude,
        agents.as_ref(),
        uninstall::Bridge::MustGo,
        uninstall::Notes::Keep,
        log,
    )?;
    Ok(())
}
