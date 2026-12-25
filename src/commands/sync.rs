// SPDX-License-Identifier: GPL-3.0-or-later

//! The `sync` command: the content step, the skills step, the outbox steps,
//! the diagnostic report, the software check, and removal orders.

use crate::auth;
use crate::cause::chain;
use crate::cli::{Args, Flag};
use crate::config::Config;
use crate::diagnostics;
use crate::link;
use crate::lock;
use crate::outbox;
use crate::removal;
use crate::schedule;
use crate::selfupdate;
use crate::sync;

use super::{CommandError, output};

/// `sync`: cuts a log past its cap, then the content step, then the skills
/// step, then the outbox steps, then the diagnostic report, then the software
/// check.
///
/// The content result waits until the outbox steps and the report ran,
/// because a failed content step does not stop them. It is returned after
/// them.
///
/// A removal order in place of a release ends the run there: brainmaker
/// removes itself, and no later step has anything left to work on.
pub(crate) fn sync_command(
    config: &Config,
    args: &Args,
    log: &dyn Fn(&str),
) -> Result<(), CommandError> {
    // Every `sync` cuts the log, because the hourly agent has no other step
    // that could.
    schedule::cut_log(config.root());
    let mut run = diagnostics::Run::new(diagnostics::Command::Sync);
    // `session-context` starts at the same moment and reads what this run
    // writes. An error here only costs that wait, so it is ignored.
    let session = lock::share(&config.session_lock_file()).ok().flatten();
    let result = sync::sync(config, args.has(Flag::Force), log);
    if let Ok(sync::Outcome::Removal(order)) = &result {
        // The removal deletes the lock file and then the root, and Windows
        // keeps a deleted file until its last handle closes.
        drop(session);
        return remove_on_order(config, order, log);
    }
    if let Ok(outcome) = &result {
        report(config, outcome, args.has(Flag::Quiet));
    }
    run.content(&result);
    if let Ok(sync::Outcome::Updated { .. } | sync::Outcome::UpToDate { .. }) = &result {
        skills_step(config, args.has(Flag::Quiet), log);
    }
    outbox_steps(config, args.has(Flag::Quiet), log, &mut run);
    // The context also shows the operator name and the rejected notes, which
    // the outbox steps write, and the report changes nothing that the context
    // reads.
    drop(session);
    diagnostics_step(config, run, log);
    result?;
    if !args.has(Flag::NoUpdateCheck) {
        report_software_check(config, args.has(Flag::Quiet));
    }
    Ok(())
}

/// Links the skills that the installed content ships, on a machine where
/// `link` ran.
///
/// A failure is a notice and never changes the exit code. The step runs before
/// the outbox steps because the hook stops `sync` after 60 seconds, and the
/// network steps come later.
fn skills_step(config: &Config, quiet: bool, log: &dyn Fn(&str)) {
    let Some(claude) = diagnostics::places().claude else {
        return;
    };
    match link::refresh_skills(config, &claude) {
        Ok(report) => {
            for name in &report.linked {
                log(&format!("Linked the skill {name}."));
            }
            for name in &report.removed {
                log(&format!("Unlinked the skill {name}."));
            }
        }
        Err(error) => {
            if !quiet {
                output::notice(format_args!(
                    "notice: cannot link the skills: {}",
                    chain(&error)
                ));
            }
        }
    }
}

/// Obeys a removal order: removes brainmaker from this machine, and tells the
/// server.
///
/// The lines that say so print past `--quiet`. The hook and the agent run
/// `sync --quiet`, and the person at the machine must be able to learn why the
/// program is gone. `log` takes the line for each path, as `uninstall` prints
/// it.
fn remove_on_order(
    config: &Config,
    order: &removal::Order,
    log: &dyn Fn(&str),
) -> Result<(), CommandError> {
    output::line(format_args!(
        "The administrator of this brainmaker ordered its removal from this machine."
    ));
    match removal::obey(config, order, log)? {
        removal::Done::Waiting => output::line(format_args!(
            "Another brainmaker run is installing content, so nothing was removed. The next \
             sync removes brainmaker."
        )),
        removal::Done::Removed {
            root_removed,
            unsent,
            left,
        } => {
            output::line(format_args!("brainmaker is removed from this machine."));
            for reason in left {
                output::line(format_args!(
                    "A part of brainmaker stays in the Claude directory: {reason}"
                ));
            }
            if !root_removed {
                output::line(format_args!(
                    "The directory {} stays, with what brainmaker did not remove.",
                    config.root().display()
                ));
            }
            match (order.outbox, unsent) {
                (_, 0) => {}
                (removal::Outbox::Keep, unsent) => output::line(format_args!(
                    "{unsent} note(s) that were never sent stay in {}.",
                    config.outbox_dir().display()
                )),
                (removal::Outbox::Remove, unsent) => {
                    output::line(format_args!(
                        "{unsent} note(s) that were never sent were removed with the outbox."
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The steps of `sync` after the content step: the outbox, `whoami`, and
/// push. Each failure is a notice, and none changes the exit code.
///
/// `whoami` and push run only when this run received a `sync` token, which
/// proves that the issuer answered. Push makes no request when the outbox is
/// empty.
///
/// `run` takes one line for each thing that these steps did, for the run log.
fn outbox_steps(config: &Config, quiet: bool, log: &dyn Fn(&str), run: &mut diagnostics::Run) {
    let notice = |message: String| {
        if !quiet {
            output::notice(format_args!("notice: {message}"));
        }
    };
    // A Mac that linked before the outbox existed never runs link again.
    if let Err(error) = outbox::ensure_dir(config) {
        notice(chain(&error));
    }
    if !auth::received(config, auth::SCOPE_SYNC) {
        return;
    }
    let operator = outbox::update_operator(config);
    run.operator(&operator);
    if let Err(error) = operator {
        notice(format!(
            "cannot ask the server for the operator name: {}",
            chain(&error)
        ));
    }
    let pushed = outbox::push(config, log);
    run.pushed(&pushed);
    match pushed {
        Ok(pushed) => {
            if pushed.busy {
                log("Another brainmaker run is sending the notes.");
            }
            if let Some(reason) = pushed.stopped {
                notice(reason);
            }
        }
        Err(error) => notice(format!("cannot send the notes: {}", chain(&error))),
    }
}

/// The last step of `sync`: writes the lines of this run to the run log, and
/// sends the diagnostic report when one is due.
///
/// A report that was not sent, or not stored, prints nothing and changes no
/// exit code. `sync` then does what it did before the report existed.
fn diagnostics_step(config: &Config, run: diagnostics::Run, log: &dyn Fn(&str)) {
    run.save(config);
    if let diagnostics::Sent::Stored(lines) = diagnostics::send(config) {
        log(&format!(
            "Sent the diagnostic report: the state of this machine, and {lines} line(s) of its \
             run log."
        ));
    }
}

/// Reports a newer binary after a sync. A failed check never fails the sync,
/// because the content is already in place.
fn report_software_check(config: &Config, quiet: bool) {
    match selfupdate::check(config) {
        Ok(selfupdate::Check::Newer { latest, .. }) => {
            if !quiet {
                output::line(format_args!(
                    "A newer brainmaker is published: {latest} (this binary is {}). Run {}.",
                    selfupdate::CURRENT_VERSION,
                    selfupdate::self_update_command()
                ));
            }
        }
        Ok(_) => {}
        Err(error) => {
            // A notice, not an error. Quiet suppresses it, and the exit code
            // stays 0.
            if !quiet {
                output::notice(format_args!(
                    "notice: cannot check for a software update: {}",
                    chain(&error)
                ));
            }
        }
    }
}

fn report(config: &Config, outcome: &sync::Outcome, quiet: bool) {
    if quiet {
        return;
    }
    match outcome {
        sync::Outcome::UpToDate { hash } => {
            output::line(format_args!("The content is up to date at {hash}."));
        }
        // A notice, not an error: the installed content is in place and the
        // exit code stays 0. Quiet suppresses it, as it does the software one.
        sync::Outcome::Unreachable { hash, error, .. } => {
            output::notice(format_args!(
                "notice: cannot check the latest content version: {error}"
            ));
            output::notice(format_args!(
                "notice: the installed content {hash} stays in place."
            ));
        }
        // A notice, for the same reason: another run is installing, and the
        // content on disk stays usable. The exit code stays 0.
        sync::Outcome::Busy { hash } => {
            output::notice(format_args!(
                "notice: another brainmaker run is installing content."
            ));
            output::notice(format_args!(
                "notice: the installed content {hash} stays in place."
            ));
        }
        sync::Outcome::Updated {
            previous,
            hash,
            stats,
        } => {
            let from = previous.as_deref().unwrap_or("<none>");
            output::line(format_args!(
                "Updated the content from {from} to {hash}: {} files, {} bytes, in {}.",
                stats.files,
                stats.bytes,
                config.content_dir().display()
            ));
        }
        // `sync_command` obeys the order before it reports an outcome.
        sync::Outcome::Removal(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::commands::fixtures::{
        NOTE, logged, outbox_routes, paths, quiet, release, settled_note,
    };
    use crate::signature;
    use crate::testutil::{Route, Server, Signer, temp_dir};

    fn args() -> Args {
        Args {
            flags: BTreeSet::from([Flag::Quiet, Flag::NoUpdateCheck]),
            ..Args::default()
        }
    }

    /// The routes of a server that publishes one signed release with the
    /// `today` skill.
    fn release_with_today(signer: &Signer) -> Vec<Route> {
        let archive = crate::testutil::zip_of(&[
            ("CLAUDE.md", b"# briefing"),
            (".claude/skills/today/SKILL.md", b"---\nname: today\n---\n"),
        ]);
        let payload = serde_json::json!({
            "hash": "a1b2c3d4",
            "sha256": crate::testutil::sha256_hex(&archive),
            "size_bytes": archive.len(),
        });
        vec![
            Route::get("/content/latest", signer.envelope(&payload.to_string())),
            Route::get("/content/a1b2c3d4.zip", archive),
        ]
    }

    #[test]
    fn sync_cuts_a_log_that_passed_its_cap() {
        use std::fmt::Write as _;

        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release(&signer));
        let dir = temp_dir("main-sync-cuts-log");
        let config = Config::for_test(&dir, &server.base());
        let mut log = String::new();
        let mut n = 0;
        while log.len() <= 1024 * 1024 {
            let _ = writeln!(log, "run {n:06} ok");
            n += 1;
        }
        let path = schedule::log_path(config.root());
        fs::create_dir_all(config.root()).unwrap();
        fs::write(&path, log).unwrap();

        sync_command(&config, &args(), &quiet).unwrap();

        let cut = fs::read_to_string(&path).unwrap();
        assert!(cut.len() <= 256 * 1024, "{} bytes", cut.len());
        assert!(
            cut.lines()
                .next()
                .is_some_and(|line| line.starts_with("run ") && line.ends_with(" ok")),
            "the cut starts inside a line"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_frees_the_session_lock_when_it_ends() {
        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release(&signer));
        let dir = temp_dir("main-sync-session-lock-freed");
        let config = Config::for_test(&dir, &server.base());

        sync_command(&config, &args(), &quiet).unwrap();

        let held = lock::acquire(&config.session_lock_file(), Duration::ZERO)
            .unwrap()
            .expect("the session lock is free once sync ends");
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_holds_the_session_lock_while_it_asks_for_the_content() {
        let signer = Signer::new();
        let server = Server::start(release(&signer));
        let dir = temp_dir("main-sync-session-lock-held");
        let config = Config::for_test(&dir, &server.base());
        let held = lock::acquire(&config.lock_file(), Duration::ZERO)
            .unwrap()
            .expect("the install lock is free");

        let thread_config = config.clone();
        let worker = std::thread::spawn(move || {
            signer.trust();
            sync_command(&thread_config, &args(), &quiet).unwrap();
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while !server
            .requests()
            .iter()
            .any(|(_, path, _)| path == "/content/latest")
        {
            assert!(Instant::now() < deadline, "sync never asked for content");
            std::thread::sleep(Duration::from_millis(5));
        }

        let session = lock::acquire(&config.session_lock_file(), Duration::ZERO).unwrap();
        assert!(
            session.is_none(),
            "the session lock stays held while sync waits for the content"
        );

        drop(held);
        worker.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_creates_the_outbox_asks_whoami_and_pushes() {
        let signer = Signer::new();
        signer.trust();
        let mut routes = vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::token("outbox:write", r#"{"access_token":"w"}"#),
            Route::get("/whoami", r#"{"client_id":"c","operator":"operator-one","display_name":"O"}"#),
            Route::post(
                "/outbox/2026-09-30-a.md",
                r#"{"id":"x","sha256":"y","operator":"operator-one","received_at":"2026-09-30T10:00:00+02:00","duplicate":false}"#,
            )
            .status(201),
        ];
        routes.extend(release(&signer));
        let server = Server::start(routes);
        let dir = temp_dir("main-sync-outbox");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(config.content_dir().join("CLAUDE.md").is_file());
        assert_eq!(
            fs::read_to_string(config.operator_file()).unwrap(),
            "operator-one\n"
        );
        assert!(
            config
                .sent_dir()
                .join("2026-09")
                .join("2026-09-30-a.md")
                .is_file()
        );
        let seen = paths(&server);
        let latest = seen.iter().position(|p| p == "/content/latest").unwrap();
        let whoami = seen.iter().position(|p| p == "/whoami").unwrap();
        let note = seen
            .iter()
            .position(|p| p == "/outbox/2026-09-30-a.md")
            .unwrap();
        assert!(latest < whoami && whoami < note, "got {seen:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_sends_the_report_headers_with_the_content_request() {
        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release(&signer));
        let dir = temp_dir("main-sync-headers");
        let config = Config::for_test(&dir, &server.base());
        settled_note(&config, "2026-09-30-a.md");

        sync_command(&config, &args(), &quiet).unwrap();

        let latest = server
            .received()
            .into_iter()
            .find(|r| r.path == "/content/latest")
            .unwrap();
        assert_eq!(
            latest.header("brainmaker-platform"),
            Some(selfupdate::platform_key().as_str())
        );
        assert_eq!(latest.header("brainmaker-content"), Some("none"));
        assert_eq!(latest.header("brainmaker-outbox"), Some("1"));
        let agent = latest.header("user-agent").unwrap();
        assert_eq!(agent, format!("brainmaker/{}", selfupdate::CURRENT_VERSION));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_creates_a_missing_outbox_with_no_credential() {
        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release(&signer));
        let dir = temp_dir("main-sync-mkdir");
        let config = Config::for_test(&dir, &server.base());

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(config.outbox_dir().is_dir());
        // No token, so no whoami and no push.
        assert!(!paths(&server).iter().any(|p| p == "/whoami"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_links_a_skill_that_a_new_release_brings() {
        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release_with_today(&signer));
        let dir = temp_dir("main-sync-link-skill");
        let root = dir.join("root");
        let claude = dir.join("claude");
        let config = Config::for_test(&root, &server.base());
        let prefix =
            link::command_prefix(&link::installed_program(config.root()), Some(config.root()))
                .unwrap();
        let settings = serde_json::json!({
            "hooks": {
                "SessionStart": [{
                    "hooks": [{
                        "type": "command",
                        "command": format!(
                            "{prefix} sync --quiet --no-update-check # brainmaker-link"
                        ),
                        "timeout": 60
                    }]
                }]
            }
        });
        fs::create_dir_all(&claude).unwrap();
        fs::write(
            claude.join("settings.json"),
            serde_json::to_string_pretty(&settings).unwrap(),
        )
        .unwrap();
        diagnostics::look_in_this_test(&claude, None);

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(
            claude
                .join("skills")
                .join("today")
                .join("SKILL.md")
                .is_file()
        );
        link::remove_link(&claude.join("skills").join("today")).unwrap();
        assert!(fs::symlink_metadata(claude.join("skills").join("today")).is_err());

        // The content is now up to date, and the link comes back.
        sync_command(&config, &args(), &quiet).unwrap();

        assert!(
            claude
                .join("skills")
                .join("today")
                .join("SKILL.md")
                .is_file()
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_links_nothing_where_link_never_ran() {
        let signer = Signer::new();
        signer.trust();
        let server = Server::start(release_with_today(&signer));
        let dir = temp_dir("main-sync-no-link");
        let root = dir.join("root");
        let claude = dir.join("claude");
        let config = Config::for_test(&root, &server.base());
        fs::create_dir_all(&claude).unwrap();
        diagnostics::look_in_this_test(&claude, None);

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(!claude.join("skills").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_token_request_skips_whoami_and_push() {
        let signer = Signer::new();
        signer.trust();
        let mut routes = vec![
            Route::token("sync", r#"{"error":"invalid_client"}"#).status(401),
            Route::token("outbox:write", r#"{"access_token":"w"}"#),
            Route::get("/whoami", r#"{"operator":"operator-one"}"#),
        ];
        routes.extend(release(&signer));
        let server = Server::start(routes);
        let dir = temp_dir("main-sync-no-token");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        // Nothing is installed, so the content failure is the result.
        assert!(sync_command(&config, &args(), &quiet).is_err());

        let seen = paths(&server);
        assert_eq!(seen, vec!["/oauth2/token"], "got {seen:?}");
        assert_eq!(outbox::counts(&config).waiting, 1);
        // The run still leaves its line, for a report that a later run sends.
        assert_eq!(logged(&config), ["content.failed"]);
        assert!(diagnostics::read_record(&config).is_none(), "no report");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_sends_the_diagnostic_report_after_the_outbox_steps() {
        let signer = Signer::new();
        signer.trust();
        let mut routes = outbox_routes();
        routes.push(Route::post("/diagnostics", r#"{"stored":2,"dropped":0}"#));
        routes.extend(release(&signer));
        let server = Server::start(routes);
        let dir = temp_dir("main-sync-report");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        sync_command(&config, &args(), &quiet).unwrap();

        let seen = paths(&server);
        let note = seen
            .iter()
            .position(|p| p == "/outbox/2026-09-30-a.md")
            .unwrap();
        let report = seen.iter().position(|p| p == "/diagnostics").unwrap();
        assert!(note < report, "got {seen:?}");
        let request = &server.received()[report];
        assert_eq!(request.header("authorization"), Some("Bearer s"));
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        let codes: Vec<&str> = body["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes, ["content.updated", "push.sent"]);
        assert_eq!(body["events"][0]["hash"], "a1b2c3d4");
        assert_eq!(body["events"][1]["count"], 1);
        // The state is read after the steps ran: the note is sent by then.
        assert_eq!(body["state"]["content"]["installed_hash"], "a1b2c3d4");
        assert_eq!(body["state"]["outbox"]["waiting"], 0);
        assert_eq!(body["state"]["outbox"]["sent"], 1);
        assert_eq!(body["state"]["outbox"]["operator"], true);
        assert_eq!(logged(&config), ["content.updated", "push.sent"]);

        // The next run is inside the interval: it leaves its line, and sends
        // no second report.
        sync_command(&config, &args(), &quiet).unwrap();
        let reports = paths(&server)
            .iter()
            .filter(|p| *p == "/diagnostics")
            .count();
        assert_eq!(reports, 1);
        assert_eq!(
            logged(&config),
            ["content.updated", "push.sent", "content.up_to_date"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_does_what_it_did_before_when_the_server_has_no_report_route() {
        // The test server answers 404 for a route that it does not have, as a
        // server older than the diagnostic report does.
        let signer = Signer::new();
        signer.trust();
        let mut routes = outbox_routes();
        routes.extend(release(&signer));
        let server = Server::start(routes);
        let dir = temp_dir("main-sync-old-server");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(config.content_dir().join("CLAUDE.md").is_file());
        assert_eq!(
            fs::read_to_string(config.operator_file()).unwrap(),
            "operator-one\n"
        );
        assert_eq!(outbox::counts(&config).waiting, 0, "the note was sent");
        // The report was tried once, and its lines wait for a later server.
        let record = diagnostics::read_record(&config).unwrap();
        assert_eq!(record.last_report_at_unix, None);
        assert_eq!(logged(&config), ["content.updated", "push.sent"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_content_step_still_sends_the_report_with_its_cause() {
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::get(
                "/content/latest",
                r#"{"error":"no content release is published"}"#,
            )
            .status(404),
            Route::get("/whoami", "not json"),
            Route::post("/diagnostics", r#"{"stored":2,"dropped":0}"#),
        ]);
        let dir = temp_dir("main-sync-report-failed");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let error = sync_command(&config, &args(), &quiet).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("404"), "got {text}");
        let request = server
            .received()
            .into_iter()
            .find(|r| r.path == "/diagnostics")
            .expect("the report was sent");
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["events"][0]["code"], "content.failed");
        assert_eq!(body["events"][0]["cause"], "http");
        assert_eq!(body["events"][0]["status"], 404);
        assert_eq!(body["events"][1]["code"], "operator.failed");
        // Neither the text of the error nor the URL is in the report.
        let text = String::from_utf8(request.body).unwrap();
        assert!(!text.contains("no content release"), "{text}");
        assert!(!text.contains("127.0.0.1"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn push_still_runs_after_a_failed_content_step() {
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::token("outbox:write", r#"{"access_token":"w"}"#),
            Route::get(
                "/content/latest",
                r#"{"error":"no content release is published"}"#,
            )
            .status(404),
            Route::get(
                "/whoami",
                r#"{"client_id":"c","operator":null,"display_name":null}"#,
            ),
            Route::post(
                "/outbox/2026-09-30-a.md",
                r#"{"received_at":"2026-09-30T10:00:00+02:00"}"#,
            )
            .status(201),
        ]);
        let dir = temp_dir("main-sync-content-failed");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");
        fs::write(config.operator_file(), "operator-one\n").unwrap();

        let error = sync_command(&config, &args(), &quiet).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("404"), "got {text}");
        assert!(!config.operator_file().exists(), "null deletes the file");
        assert_eq!(outbox::counts(&config).waiting, 0, "the note was sent");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The body of a `410 Gone` answer with a removal order for the client
    /// of the test credentials, signed by `signer`.
    fn gone_with_order(signer: &Signer, outbox: &str) -> String {
        let order = serde_json::json!({
            "order": "remove",
            "client_id": "the-client-id",
            "outbox": outbox,
            "issued_at": 1_791_300_000u64,
        });
        format!(
            r#"{{"error":"this client is retired","removal":{}}}"#,
            signer.envelope(&order.to_string())
        )
    }

    /// The routes of a server that offers one release to the first content
    /// check, and a removal order to every later one.
    fn release_then_order(signer: &Signer, order_signer: &Signer, outbox: &str) -> Vec<Route> {
        let mut routes = outbox_routes();
        for route in release(signer) {
            if route.path == "/content/latest" {
                routes.push(route.then(410, gone_with_order(order_signer, outbox)));
            } else {
                routes.push(route);
            }
        }
        routes.push(Route::post("/diagnostics", r#"{"stored":0,"dropped":0}"#));
        routes.push(Route::post("/diagnostics/removal", "{}"));
        routes
    }

    #[test]
    fn sync_obeys_a_removal_order_and_tells_the_server() {
        let signer = Signer::new();
        signer.trust();
        let admin = Signer::new();
        admin.trust_for_removal();
        let server = Server::start(release_then_order(&signer, &admin, "keep"));
        let dir = temp_dir("main-sync-removal");
        let root = dir.join("root");
        let claude = dir.join("claude");
        fs::create_dir_all(&claude).unwrap();
        fs::write(
            claude.join("CLAUDE.md"),
            "# Mine\n\n<!-- brainmaker-link: start -->\nShared.\n<!-- brainmaker-link: end -->\n",
        )
        .unwrap();
        diagnostics::look_in_this_test(&claude, None);
        let config = Config::for_test_with_credentials(&root, &server.base(), &server.base());

        // The first sync installs the content, as on any other day.
        sync_command(&config, &args(), &quiet).unwrap();
        assert!(config.content_dir().join("CLAUDE.md").is_file());
        fs::write(config.outbox_dir().join("2026-10-06-b.md"), NOTE).unwrap();
        let before = paths(&server).len();

        // The second one receives the order.
        sync_command(&config, &args(), &quiet).unwrap();

        assert!(!config.content_dir().exists(), "the content is gone");
        assert!(!config.state_file().exists());
        assert!(!config.run_log_file().exists());
        assert!(!config.operator_file().exists());
        assert_eq!(
            fs::read_to_string(claude.join("CLAUDE.md")).unwrap(),
            "# Mine\n",
            "the block that link wrote is gone, and the rest stays"
        );
        // The order says keep, so the note that was never sent stays.
        assert!(config.outbox_dir().join("2026-10-06-b.md").is_file());

        // After the order, the run asks nothing but the removal report: no
        // whoami, no note, and no diagnostic report.
        let after: Vec<String> = paths(&server).split_off(before);
        assert_eq!(after, ["/content/latest", "/diagnostics/removal"]);
        let report = server.received().pop().unwrap();
        let body: serde_json::Value = serde_json::from_slice(&report.body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "schema": 1,
                "outcome": "removed",
                "root": "kept",
                "notes_unsent": 1,
            })
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_removal_order_can_take_the_outbox_and_the_root() {
        let signer = Signer::new();
        signer.trust();
        let admin = Signer::new();
        admin.trust_for_removal();
        let server = Server::start(release_then_order(&signer, &admin, "remove"));
        let dir = temp_dir("main-sync-removal-outbox");
        let root = dir.join("root");
        diagnostics::look_in_this_test(&dir.join("claude"), None);
        let config = Config::for_test_with_credentials(&root, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        // The first sync installs the content and sends the note.
        sync_command(&config, &args(), &quiet).unwrap();
        assert_eq!(outbox::sent_count(&config, 10), 1);

        sync_command(&config, &args(), &quiet).unwrap();

        assert!(!root.exists(), "nothing of brainmaker is left");
        let report = server.received().pop().unwrap();
        assert_eq!(report.path, "/diagnostics/removal");
        let body: serde_json::Value = serde_json::from_slice(&report.body).unwrap();
        assert_eq!(body["root"], "removed");
        assert_eq!(body["notes_unsent"], 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sync_keeps_everything_when_it_does_not_trust_the_order() {
        // The content key signs the order. It is not a removal key, so a
        // server that holds the content key removes no client.
        let signer = Signer::new();
        signer.trust();
        signature::trust_for_removal_in_this_test(&[]);
        let server = Server::start(release_then_order(&signer, &signer, "remove"));
        let dir = temp_dir("main-sync-removal-untrusted");
        let root = dir.join("root");
        diagnostics::look_in_this_test(&dir.join("claude"), None);
        let config = Config::for_test_with_credentials(&root, &server.base(), &server.base());

        sync_command(&config, &args(), &quiet).unwrap();
        // The check fails, the content stays, and the run exits 0, as it
        // does when the server cannot be reached.
        sync_command(&config, &args(), &quiet).unwrap();

        assert!(config.content_dir().join("CLAUDE.md").is_file());
        assert!(config.state_file().is_file());
        assert!(!paths(&server).iter().any(|p| p == "/diagnostics/removal"));
        // The run log names the status and the cause, for `admin diagnose`.
        let last = fs::read_to_string(config.run_log_file())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .rfind(|line| line["code"] == "content.unreachable")
            .expect("the failed check left a line");
        assert_eq!(last["cause"], "signature");
        assert_eq!(last["status"], 410);
        fs::remove_dir_all(&dir).unwrap();
    }
}
