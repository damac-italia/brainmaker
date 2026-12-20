// SPDX-License-Identifier: GPL-3.0-or-later

//! The `admin` commands: the notes, the fleet state, the syncs, the
//! diagnoses, and the removal orders.

use std::io::{IsTerminal, Write};

use crate::admin;
use crate::cli::{self, Args, Flag};
use crate::config::Config;
use crate::removal;
use crate::uninstall;

use super::CommandError;

/// `admin pull-outbox <DIR>`. It fails when a note could not be written; that
/// note stays on the server for the next run.
pub(crate) fn admin_pull_outbox(
    config: &Config,
    args: &Args,
    log: &dyn Fn(&str),
) -> Result<(), CommandError> {
    let dir = args
        .target
        .as_deref()
        .map(std::path::PathBuf::from)
        .ok_or(CommandError::NoDirectory)?;
    let pulled = admin::pull_outbox(config, &dir, log)?;
    log(&format!(
        "Collected {} note(s) into {}, and the server marked {} as collected.",
        pulled.written.len(),
        dir.display(),
        pulled.acked
    ));
    if !pulled.failed.is_empty() {
        return Err(CommandError::NotesNotWritten {
            count: pulled.failed.len(),
        });
    }
    Ok(())
}

/// `admin status`, as lines or, with `--json`, as the admin's brief.
pub(crate) fn admin_status(config: &Config, args: &Args) -> Result<(), CommandError> {
    let state = admin::team_state(&admin::fleet(config)?);
    if args.has(Flag::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(&state).map_err(CommandError::Json)?
        );
    } else {
        for line in admin::status_lines(&state) {
            println!("{line}");
        }
    }
    Ok(())
}

/// `admin syncs <OPERATOR>` and `admin syncs --client <CLIENT-ID>`.
pub(crate) fn admin_syncs(config: &Config, args: &Args) -> Result<(), CommandError> {
    let selector = match (&args.client, &args.target) {
        (Some(client), _) => admin::Selector::Client(client.clone()),
        (None, Some(operator)) => admin::Selector::Operator(operator.clone()),
        (None, None) => return Err(CommandError::NoSelector { command: "syncs" }),
    };
    let limit = args.limit.unwrap_or(cli::DEFAULT_SYNCS_LIMIT);
    let rows = admin::syncs(config, &selector, limit)?;
    if args.has(Flag::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).map_err(CommandError::Json)?
        );
    } else if rows.is_empty() {
        println!("The server logs no sync for it.");
    } else {
        for row in &rows {
            println!("{}", admin::sync_line(row));
        }
    }
    Ok(())
}

/// `admin diagnose <OPERATOR>` and `admin diagnose --client <CLIENT-ID>`.
pub(crate) fn admin_diagnose(config: &Config, args: &Args) -> Result<(), CommandError> {
    let selector = match (&args.client, &args.target) {
        (Some(client), _) => admin::Selector::Client(client.clone()),
        (None, Some(operator)) => admin::Selector::Operator(operator.clone()),
        (None, None) => {
            return Err(CommandError::NoSelector {
                command: "diagnose",
            });
        }
    };
    let limit = args.limit.unwrap_or(cli::DEFAULT_DIAGNOSE_LIMIT);
    let diagnoses = admin::diagnose(config, &selector, limit)?;
    if args.has(Flag::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(&diagnoses).map_err(CommandError::Json)?
        );
        return Ok(());
    }
    for (index, diagnosis) in diagnoses.iter().enumerate() {
        if index > 0 {
            println!();
        }
        for line in admin::diagnosis_lines(diagnosis) {
            println!("{line}");
        }
    }
    Ok(())
}

/// `admin retire <OPERATOR>` and `admin retire --client <CLIENT-ID>`: signs
/// one removal order for each client, and stores it on the server.
///
/// The question prints past `--quiet`, as the one of `uninstall` does. With
/// no terminal to ask on, only `--yes` lets the command run.
pub(crate) fn admin_retire(
    config: &Config,
    args: &Args,
    log: &dyn Fn(&str),
) -> Result<(), CommandError> {
    let selector = match (&args.client, &args.target) {
        (Some(client), _) => admin::Selector::Client(client.clone()),
        (None, Some(operator)) => admin::Selector::Operator(operator.clone()),
        (None, None) => return Err(CommandError::NoSelector { command: "retire" }),
    };
    let plan = admin::retire_plan(config, &selector)?;
    for (client_id, ordered_at) in &plan.ordered {
        log(&format!(
            "{client_id} already holds a removal order, stored at {ordered_at}."
        ));
    }
    if plan.targets.is_empty() {
        log("Nothing to store. Read where each removal stands with admin diagnose.");
        return Ok(());
    }

    // Before the question: a key that cannot sign must not cost an answer.
    let key = args
        .key
        .clone()
        .unwrap_or_else(|| config.removal_key_file());
    let signer = removal::Signer::load(&key)?;
    let outbox = if args.has(Flag::RemoveOutbox) {
        removal::Outbox::Remove
    } else {
        removal::Outbox::Keep
    };

    if !args.has(Flag::Yes) {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return Err(CommandError::RetireNeedsYes);
        }
        print!("{}", admin::retire_question(&plan, outbox));
        std::io::stdout().flush().map_err(CommandError::Question)?;
        let mut answer = String::new();
        stdin.read_line(&mut answer).map_err(CommandError::Answer)?;
        if !uninstall::is_yes(&answer) {
            log("Nothing was stored.");
            return Ok(());
        }
    }

    admin::retire(config, &signer, &plan.targets, outbox, log)?;
    log(
        "Each client removes brainmaker at its next sync. Read where each removal stands with admin diagnose.",
    );
    log(
        "Revoke a client at the issuer only after it reported the removal: a client that the issuer refuses never receives the order.",
    );
    Ok(())
}
