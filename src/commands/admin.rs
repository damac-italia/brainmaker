// SPDX-License-Identifier: GPL-3.0-or-later

//! The `admin` commands: the notes, the fleet state, the syncs, the
//! diagnoses, and the removal orders.

use std::io::{IsTerminal, Write};

use crate::admin;
use crate::cli::{self, Args, Flag};
use crate::config::Config;
use crate::removal;
use crate::uninstall;

use super::{CommandError, output};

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
        let document = serde_json::to_string_pretty(&state).map_err(CommandError::Json)?;
        output::document(&format!("{document}\n")).map_err(CommandError::Output)?;
    } else {
        for line in admin::status_lines(&state) {
            output::line(format_args!("{line}"));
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
        let document = serde_json::to_string_pretty(&rows).map_err(CommandError::Json)?;
        output::document(&format!("{document}\n")).map_err(CommandError::Output)?;
    } else if rows.is_empty() {
        output::line(format_args!("The server logs no sync for it."));
    } else {
        for row in &rows {
            output::line(format_args!("{}", admin::sync_line(row)));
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
        let document = serde_json::to_string_pretty(&diagnoses).map_err(CommandError::Json)?;
        output::document(&format!("{document}\n")).map_err(CommandError::Output)?;
        return Ok(());
    }
    for (index, diagnosis) in diagnoses.iter().enumerate() {
        if index > 0 {
            output::line(format_args!(""));
        }
        for line in admin::diagnosis_lines(diagnosis) {
            output::line(format_args!("{line}"));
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
    let outbox = if args.has(Flag::RemoveOutbox) {
        removal::Outbox::Remove
    } else {
        removal::Outbox::Keep
    };
    for held in &plan.ordered {
        let what = match held.outbox {
            removal::Outbox::Keep => "It keeps the outbox.",
            removal::Outbox::Remove => "It removes the outbox too.",
        };
        log(&format!(
            "{} already holds a removal order, stored at {}. {what}",
            held.client_id, held.stored_at
        ));
    }
    let kept_outbox: Vec<String> = if outbox == removal::Outbox::Remove {
        plan.ordered
            .iter()
            .filter(|held| held.outbox == removal::Outbox::Keep)
            .map(|held| held.client_id.clone())
            .collect()
    } else {
        Vec::new()
    };
    if plan.targets.is_empty() {
        if !kept_outbox.is_empty() {
            return Err(CommandError::OutboxStays {
                clients: kept_outbox,
            });
        }
        log("Nothing to store. Read where each removal stands with admin diagnose.");
        return Ok(());
    }

    // Before the question: a key that cannot sign must not cost an answer.
    let key = args
        .key
        .clone()
        .unwrap_or_else(|| config.removal_key_file());
    let signer = removal::Signer::load(&key)?;

    if !args.has(Flag::Yes) {
        let stdin = std::io::stdin();
        if !stdin.is_terminal() {
            return Err(CommandError::RetireNeedsYes);
        }
        let question = admin::retire_question(&plan, outbox);
        let mut stdout = std::io::stdout().lock();
        write!(stdout, "{question}").map_err(CommandError::Question)?;
        stdout.flush().map_err(CommandError::Question)?;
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
    if !kept_outbox.is_empty() {
        return Err(CommandError::OutboxStays {
            clients: kept_outbox,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::testutil::{Route, Server, temp_dir};

    fn keep_order_server() -> Server {
        let fleet = json!({
            "generated_at": "2026-10-06T12:10:00+02:00",
            "bundle": { "version": "a377aa94", "published_at": "2026-10-06T10:00:00+02:00", "files": 1 },
            "clients": [{
                "client_id": "brainmaker-sync-b",
                "operator": "operator-one",
                "display_name": "operator-one",
                "retired": true,
                "first_seen_at": "2026-10-05T10:00:03+02:00",
                "last_seen_at": "2026-10-05T10:00:03+02:00",
                "last_ip": "203.0.113.7",
                "last_user_agent": "brainmaker/0.1.10",
                "platform": "darwin-arm64",
                "brainmaker_version": "0.1.10",
                "content_version": "a377aa94",
                "outbox_pending": 0,
                "last_push_at": null,
                "notes_pushed_total": 0,
                "notes_pushed_7d": 0
            }]
        })
        .to_string();
        let removal = json!({
            "client_id": "brainmaker-sync-b",
            "removal": {
                "ordered_at": "2026-10-06T12:00:00+02:00",
                "ordered_by": "brainmaker-admin-example",
                "outbox": "keep",
                "served_at": null,
                "report": null
            }
        })
        .to_string();
        Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get("/admin/clients", fleet),
            Route::get("/admin/clients/brainmaker-sync-b/removal", removal),
        ])
    }

    #[test]
    fn remove_outbox_for_a_client_with_a_keep_order_is_an_error() {
        let server = keep_order_server();
        let dir = temp_dir("cmd-admin-retire-keep");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let mut args = Args {
            target: Some("operator-one".to_string()),
            ..Args::default()
        };
        args.flags.insert(Flag::Yes);
        args.flags.insert(Flag::RemoveOutbox);

        let lines = RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());
        let error = admin_retire(&config, &args, &log).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("brainmaker-sync-b"), "{text}");
        assert!(text.contains("without --remove-outbox"), "{text}");
        assert!(text.contains("its outbox stays on that machine"), "{text}");
        assert!(
            lines
                .borrow()
                .iter()
                .any(|line| line.contains("It keeps the outbox.")),
            "{:?}",
            lines.borrow()
        );
        assert!(
            !lines
                .borrow()
                .iter()
                .any(|line| line.contains("Nothing to store.")),
            "{:?}",
            lines.borrow()
        );
        assert!(
            server
                .received()
                .iter()
                .all(|request| request.method != "PUT")
        );

        args.flags.remove(&Flag::RemoveOutbox);
        lines.borrow_mut().clear();
        admin_retire(&config, &args, &log).unwrap();
        assert!(
            lines
                .borrow()
                .iter()
                .any(|line| line.contains("It keeps the outbox.")),
            "{:?}",
            lines.borrow()
        );
        assert!(
            lines
                .borrow()
                .iter()
                .any(|line| line.contains("Nothing to store.")),
            "{:?}",
            lines.borrow()
        );
        assert!(
            server
                .received()
                .iter()
                .all(|request| request.method != "PUT")
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
