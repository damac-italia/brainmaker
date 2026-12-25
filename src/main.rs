// SPDX-License-Identifier: GPL-3.0-or-later
//
// brainmaker — keeps ~/.brainmaker/content in step with the content API.
// Copyright (C) 2026 atom7xyz
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! brainmaker keeps `~/.brainmaker/content/` in step with the content API.

mod admin;
mod archive;
mod auth;
mod cause;
mod cli;
mod commands;
mod config;
mod diagnostics;
mod digest;
mod files;
mod link;
mod lock;
mod outbox;
mod provision;
mod remote;
mod removal;
mod schedule;
mod secretstore;
mod selfupdate;
mod signature;
mod state;
mod sync;
#[cfg(test)]
mod testutil;
mod uninstall;
mod url;
mod version;

use std::process::ExitCode;

use cause::chain;
use cli::{Action, Args, Command, Flag};
use commands::output;
use commands::{
    CommandError, Recorded, admin_diagnose, admin_pull_outbox, admin_retire, admin_status,
    admin_syncs, agents, push, record, self_update, status, sync_command, uninstall,
};
use config::Config;

fn main() -> ExitCode {
    let mut raw = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(argument) => raw.push(argument),
            Err(_) => {
                output::notice(format_args!(
                    "error: an argument is not valid Unicode; run brainmaker --help"
                ));
                return ExitCode::FAILURE;
            }
        }
    }
    match execute(raw.into_iter()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            output::notice(format_args!("error: {text}"));
            ExitCode::FAILURE
        }
    }
}

/// Runs the command that the arguments after the program name ask for.
///
/// A failure is the text that `main` prints after `error: `.
fn execute(raw: impl Iterator<Item = String>) -> Result<(), String> {
    let args = match cli::parse(raw).map_err(|error| error.to_string())? {
        Action::Help => return write_document(cli::HELP),
        Action::AdminHelp => return write_document(cli::ADMIN_HELP),
        Action::Version => {
            return write_document(&format!("brainmaker {}\n", selfupdate::CURRENT_VERSION));
        }
        Action::Run(args) => *args,
    };

    run(&args).map_err(|error| chain(&error))
}

/// Writes the product of the command, and reports a failed write as an error.
fn write_document(text: &str) -> Result<(), String> {
    output::document(text).map_err(|error| chain(&CommandError::Output(error)))
}

fn run(args: &Args) -> Result<(), CommandError> {
    let quiet = args.has(Flag::Quiet);
    // With --json, standard output holds the document and nothing else, so
    // every other line goes to standard error.
    let json = args.has(Flag::Json);
    let log = move |message: &str| {
        if quiet {
        } else if json {
            output::notice(format_args!("{message}"));
        } else {
            output::line(format_args!("{message}"));
        }
    };

    // `uninstall` loads no settings: it must also run where the sealed store
    // no longer opens, and an import would only write what it then removes.
    if args.command == Command::Uninstall {
        return uninstall(args, &log);
    }

    let options = config::Options {
        root: args.dir.clone(),
        base_url: args.url.clone(),
        config: args.config.clone(),
        keep_config: args.has(Flag::KeepConfig),
    };
    let config = Config::load(&options, &log)?;

    match args.command {
        Command::Status => {
            status(&config);
            Ok(())
        }
        Command::Link => {
            let claude = match args.claude_dir.clone() {
                Some(path) => path,
                None => link::claude_dir()?,
            };
            let agents = agents(args)?;
            let linked = link::link(&config, &claude, agents.as_ref(), &log);
            record(&config, &Recorded::LINK, &linked);
            linked?;
            Ok(())
        }
        Command::Unlink => {
            let claude = match args.claude_dir.clone() {
                Some(path) => path,
                None => link::claude_dir()?,
            };
            let agents = agents(args)?;
            let unlinked = link::unlink(&config, &claude, agents.as_ref(), &log);
            record(&config, &Recorded::UNLINK, &unlinked);
            unlinked?;
            Ok(())
        }
        Command::Uninstall => unreachable!("uninstall returns before the settings load"),
        // The hook reads stdout as JSON, so this one prints past --quiet.
        Command::SessionContext => {
            link::wait_for_sync(&config);
            let context = link::session_context(&config)?;
            output::document(&format!("{context}\n")).map_err(CommandError::Output)?;
            Ok(())
        }
        Command::SelfUpdate => {
            let mut run = diagnostics::Run::new(diagnostics::Command::SelfUpdate);
            let updated = self_update(&config, args, &log, &mut run);
            // A failure that named itself, such as a missing build, has its
            // line already.
            if let (Err(error), true) = (&updated, run.is_empty()) {
                run.failed(diagnostics::Code::UpdateFailed, error);
            }
            run.save(&config);
            updated?;
            Ok(())
        }
        Command::Sync => sync_command(&config, args, &log),
        Command::Push => push(&config, &log),
        Command::AdminPullOutbox => admin_pull_outbox(&config, args, &log),
        Command::AdminStatus => admin_status(&config, args),
        Command::AdminSyncs => admin_syncs(&config, args),
        Command::AdminDiagnose => admin_diagnose(&config, args),
        Command::AdminRetire => admin_retire(&config, args, &log),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::commands::fixtures::release;
    use crate::testutil::{Route, Server, Signer, temp_dir};

    /// What `main` prints after `error: ` for `command` against a server
    /// that answers with `routes`, with the URL and the folder of the test
    /// replaced, and the last line of the run log as its words.
    ///
    /// `tests/command_line.rs` records every failure that needs no trusted
    /// signature.
    fn failure(routes: Vec<Route>, command: &[&str], before: &dyn Fn(&Path)) -> (String, String) {
        let server = Server::start(routes);
        let dir = temp_dir("main-output");
        before(&dir);
        let base = server.base();
        let root = dir.display().to_string();
        let raw = [command, &["--url", &base, "--dir", &root]].concat();

        let text = execute(raw.into_iter().map(str::to_string)).unwrap_err();

        let log = fs::read_to_string(dir.join("diagnostics.jsonl")).unwrap();
        let last: serde_json::Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        let words: Vec<&str> = ["code", "cause", "version"]
            .iter()
            .filter_map(|key| last[key].as_str())
            .collect();
        let words = words.join(" ");
        fs::remove_dir_all(&dir).unwrap();
        (
            text.replace(&base, "<server>").replace(&root, "<dir>"),
            words,
        )
    }

    fn installed_with_sequence_7(dir: &Path) {
        fs::create_dir_all(dir.join("content")).unwrap();
        fs::write(
            dir.join("state.json"),
            r#"{"hash":"ffffffff","updated_at_unix":1790000000,"sequence":7}"#,
        )
        .unwrap();
    }

    #[test]
    fn a_signed_release_that_cannot_install_prints_what_it_printed_before() {
        let signer = Signer::new();
        signer.trust();
        let sha256 = crate::testutil::sha256_hex(b"archive");
        let release = |payload: serde_json::Value| {
            vec![
                Route::get("/content/latest", signer.envelope(&payload.to_string())),
                Route::get("/content/a1b2c3d4.zip", b"archive"),
            ]
        };
        let nothing = |_: &Path| {};
        let sync = ["sync"];

        let order = serde_json::json!({
            "hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 7, "sequence": 6,
        });
        assert_eq!(
            failure(release(order), &sync, &installed_with_sequence_7),
            (
                "the server offers a content release with the sequence 6, and the installed one \
                 has the sequence 7. brainmaker installs only a newer release. If this rollback \
                 is intended, run sync --force"
                    .to_string(),
                "content.failed order".to_string()
            )
        );
        let no_sequence = serde_json::json!({
            "hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 7,
        });
        assert_eq!(
            failure(
                release(no_sequence.clone()),
                &sync,
                &installed_with_sequence_7
            ),
            (
                "the server offers a content release with no sequence, and the installed one has \
                 the sequence 7. Sign the release with a current brainmaker-sign. If this \
                 rollback is intended, run sync --force"
                    .to_string(),
                "content.failed order".to_string()
            )
        );

        // The archive is not the one that the release describes, or no zip.
        let cases = [
            (
                no_sequence,
                "<dir>/.download.zip is not a valid zip archive: invalid Zip archive: Could not \
                 find EOCD",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 8}),
                "the archive is 7 bytes, and the signed content release says 8",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4", "sha256": "0".repeat(64), "size_bytes": 7}),
                "the download does not match the signed content release: expected \
                 0000000000000000000000000000000000000000000000000000000000000000, got <sha256>",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4", "sha256": "xyz", "size_bytes": 7}),
                "the content release carries the invalid SHA-256 \"xyz\"; expected 64 hexadecimal \
                 characters",
            ),
            (
                serde_json::json!({"hash": "../../x", "sha256": sha256, "size_bytes": 7}),
                "the server returned the invalid content hash \"../../x\"; expected 8 ASCII \
                 alphanumeric characters",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 0}),
                "the content release claims a size of 0 bytes",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 536_870_913}),
                "the content release claims 536870913 bytes, past the limit of 536870912",
            ),
            (
                serde_json::json!({"hash": "a1b2c3d4"}),
                "the signed content release from <server>/content/latest is not usable: missing \
                 field `sha256` at line 1 column 19",
            ),
        ];
        for (payload, expected) in cases {
            let (text, words) = failure(release(payload), &sync, &nothing);
            let text = text.replace(&sha256, "<sha256>").replace('\\', "/");
            assert_eq!(text, expected);
            assert_eq!(words, "content.failed other");
        }

        // The archive is not on the server, and then it is empty.
        let payload = serde_json::json!({"hash": "a1b2c3d4", "sha256": sha256, "size_bytes": 7});
        let mut routes = release(payload);
        routes[1] = Route::get("/content/a1b2c3d4.zip", "").status(503);
        assert_eq!(
            failure(routes, &sync, &nothing),
            (
                "cannot download <server>/content/a1b2c3d4.zip: the server returned HTTP 503"
                    .to_string(),
                "content.failed http".to_string()
            )
        );
    }

    #[test]
    fn a_busy_lock_prints_what_it_printed_before() {
        let signer = Signer::new();
        signer.trust();
        let held = std::cell::RefCell::new(None);
        let (text, words) = failure(release(&signer), &["sync"], &|dir| {
            let lock = lock::acquire(&dir.join(".lock"), Duration::ZERO).unwrap();
            *held.borrow_mut() = lock;
        });
        assert_eq!(
            text,
            "another brainmaker run is installing content in <dir>; run the command again when it \
             ends"
        );
        assert_eq!(words, "content.failed other");
    }

    #[test]
    fn an_update_that_cannot_install_prints_what_it_printed_before() {
        let signer = Signer::new();
        signer.trust();
        let update = |version: &str, platforms: serde_json::Value, command: &[&str]| {
            let payload = serde_json::json!({"version": version, "platforms": platforms});
            let envelope = signer.envelope(&payload.to_string());
            let (text, words) = failure(
                vec![Route::get("/software/brainmaker", envelope)],
                command,
                &|_| {},
            );
            let text = text.replace(&selfupdate::platform_key(), "<platform>");
            (text, words)
        };
        let here =
            |sha256: &str| serde_json::json!({ selfupdate::platform_key(): {"sha256": sha256} });
        let other = serde_json::json!({"plan9-mips": {"sha256": "x"}});
        let current = selfupdate::CURRENT_VERSION;

        assert_eq!(
            update("9.9.9", other.clone(), &["self-update"]),
            (
                "version 9.9.9 is published, but the manifest has no build for <platform>; it \
                 offers plan9-mips"
                    .to_string(),
                "update.no_build 9.9.9".to_string()
            )
        );
        assert_eq!(
            update(current, other, &["self-update", "--force"]).0,
            format!(
                "--force cannot reinstall {current}, because the manifest has no build for \
                 <platform>"
            )
        );
        assert_eq!(
            update("not a version", here("x"), &["self-update"]),
            (
                "<server>/software/brainmaker returned the invalid version string \"not a \
                 version\""
                    .to_string(),
                "update.failed other".to_string()
            )
        );
        assert_eq!(
            update("9.9.9", here("x"), &["self-update"]).0,
            "the manifest carries the invalid SHA-256 \"x\"; expected 64 hexadecimal characters"
        );
        let (text, words) = update("9.9.9", here(&"0".repeat(64)), &["self-update"]);
        assert_eq!(
            text,
            "cannot download <server>/software/brainmaker-9.9.9-<platform>: the server returned \
             HTTP 404 Not Found: no such route"
                .replace(
                    "<platform>:",
                    &format!("<platform>{}:", std::env::consts::EXE_SUFFIX)
                )
        );
        assert_eq!(words, "update.failed http");
    }
}
