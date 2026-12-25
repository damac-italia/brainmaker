// SPDX-License-Identifier: GPL-3.0-or-later

//! The diagnostic report: what it holds, when it goes, and how it is sent.
//! A report is the state of this machine and the new lines of the run log;
//! the server stores each event once.

use std::fs;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::auth;
use crate::config::{Config, MAX_REPORT_BYTES};
use crate::lock;
use crate::outbox;
use crate::remote::{self, RemoteError};

use super::event::Event;
use super::now_unix;
use super::run_log::{read_log, unsent};
use super::state::{State, state};

/// The version of the shape of a report. The server refuses any other.
pub const SCHEMA: u32 = 1;

/// Shortest time between two reports of one machine. A report that failed
/// counts too, so a server that does not answer is asked no more often.
pub const REPORT_INTERVAL: Duration = Duration::from_mins(30);

/// The wait before the next report once a `link` or an `unlink` worked.
///
/// It is not zero. On macOS, `link` loads the hourly agent, which runs `sync`
/// at once, a few seconds after the installer's own `sync` sent a report. The
/// server refuses a second report of one client inside a minute, and a
/// refused report waits for the whole interval.
pub const WAIT_AFTER_LINK: Duration = Duration::from_secs(90);

/// Most lines of the run log that one report carries. The older lines go
/// first, and the rest goes with the next report.
pub const MAX_EVENTS_PER_REPORT: usize = 200;

/// The body of a report.
#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    state: &'a State,
    events: &'a [Event],
}

/// What `diagnostics.json` records: the last try, the last report that the
/// server stored, and the last line of the run log that it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub last_attempt_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report_at_unix: Option<u64>,
    /// The id of the newest event that the server holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_through: Option<String>,
}

/// Reads `diagnostics.json`. A missing or damaged file reads as no report.
pub fn read_record(config: &Config) -> Option<Record> {
    let text = fs::read_to_string(config.report_record_file()).ok()?;
    serde_json::from_str(&text).ok()
}

/// Writes `diagnostics.json` through a temporary file and a rename.
fn write_record(config: &Config, record: &Record) -> std::io::Result<()> {
    let path = config.report_record_file();
    let temp = outbox::temporary_path(&path);
    fs::write(&temp, serde_json::to_string_pretty(record)?)?;
    fs::rename(&temp, &path)
}

/// Makes the next report due [`WAIT_AFTER_LINK`] from now, when the interval
/// would make it wait longer.
///
/// `link` and `unlink` call this when they worked. The installer runs `sync`
/// and then `link`, so the first report says that the hook is absent, and the
/// admin would read that for the whole interval.
pub fn make_due(config: &Config) {
    let Some(mut record) = read_record(config) else {
        return;
    };
    let wait = REPORT_INTERVAL.saturating_sub(WAIT_AFTER_LINK).as_secs();
    let sooner = now_unix().saturating_sub(wait);
    if record.last_attempt_at_unix > sooner {
        record.last_attempt_at_unix = sooner;
        let _ = write_record(config, &record);
    }
}

/// True when the interval has passed since the last try. A last try in the
/// future is a clock that went back, and it counts as passed.
fn due(record: &Record, now: u64) -> bool {
    now < record.last_attempt_at_unix
        || now - record.last_attempt_at_unix >= REPORT_INTERVAL.as_secs()
}

/// The report as text, and how many of `events` it holds. The count goes down
/// until the text fits in [`MAX_REPORT_BYTES`].
fn render(state: &State, events: &[Event]) -> Option<(String, usize)> {
    let mut count = events.len();
    loop {
        let report = Report {
            schema: SCHEMA,
            state,
            events: &events[..count],
        };
        let body = serde_json::to_string(&report).ok()?;
        if body.len() as u64 <= MAX_REPORT_BYTES {
            return Some((body, count));
        }
        if count == 0 {
            return None;
        }
        count /= 2;
    }
}

/// What one call of [`send`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// This run received no `sync` token, so the issuer did not answer it.
    NoToken,
    /// The last report, or the last try, is younger than the interval.
    NotDue,
    /// Another run sends a report now.
    Busy,
    /// The server stored the report, with this many lines of the run log.
    Stored(usize),
    /// The server did not store the report, or did not answer.
    Failed,
}

/// Sends the report when one is due.
///
/// It never fails and never prints: a report is no part of what `sync` is
/// for. A report that the server did not store leaves the lines of the run
/// log for the next one, and the next try waits for the interval too.
pub fn send(config: &Config) -> Sent {
    if !auth::received(config, auth::SCOPE_SYNC) {
        return Sent::NoToken;
    }
    let now = now_unix();
    if !due(&read_record(config).unwrap_or_default(), now) {
        return Sent::NotDue;
    }
    let Ok(Some(_lock)) = lock::acquire(&config.report_lock_file(), Duration::ZERO) else {
        return Sent::Busy;
    };
    // The run that held the lock a moment ago may have sent a report.
    let mut record = read_record(config).unwrap_or_default();
    if !due(&record, now) {
        return Sent::NotDue;
    }

    let events = unsent(
        read_log(&config.run_log_file()),
        record.sent_through.as_deref(),
    );
    let Some((body, count)) = render(&state(config), &events) else {
        return Sent::Failed;
    };
    record.last_attempt_at_unix = now;
    let stored = auth::bearer(config, auth::SCOPE_SYNC)
        .map_err(RemoteError::from)
        .and_then(|token| remote::post_diagnostics(config, &body, token.as_deref()))
        .is_ok_and(|answer| (200..300).contains(&answer.status));
    if stored {
        record.last_report_at_unix = Some(now);
        if let Some(last) = count.checked_sub(1).and_then(|index| events.get(index)) {
            record.sent_through = Some(last.id.clone());
        }
    }
    let _ = write_record(config, &record);
    if stored {
        Sent::Stored(count)
    } else {
        Sent::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::cause::Cause;
    use crate::diagnostics::MAX_COUNT;
    use crate::diagnostics::event::{Code, Command};
    use crate::diagnostics::fixtures::{save_a_sync, settled_note, up_to_date};
    use crate::diagnostics::run_log::{MAX_LINE_BYTES, Run};
    use crate::outbox::Rule;
    use crate::remote::RequestError;
    use crate::selfupdate;
    use crate::sync::SyncError;
    use crate::testutil::{Route, Server, temp_dir};

    fn quiet(_: &str) {}

    /// A server that gives a `sync` token, and `routes` after it.
    fn server_with(routes: Vec<Route>) -> Server {
        let mut all = vec![Route::token(
            "sync",
            r#"{"access_token":"sync-token-value"}"#,
        )];
        all.extend(routes);
        Server::start(all)
    }

    fn stored() -> Route {
        Route::post("/diagnostics", r#"{"stored":1,"dropped":0}"#)
    }

    /// A configuration whose run already received its `sync` token.
    fn config_for(server: &Server, tag: &str) -> (PathBuf, Config) {
        let dir = temp_dir(tag);
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        auth::bearer(&config, auth::SCOPE_SYNC).unwrap();
        (dir, config)
    }

    /// The bodies of the reports that the server received, as JSON.
    fn reports(server: &Server) -> Vec<serde_json::Value> {
        server
            .received()
            .iter()
            .filter(|request| request.path == "/diagnostics")
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    }

    /// Makes the next report due, as if the interval had passed.
    fn pass_the_interval(config: &Config) {
        let mut record = read_record(config).unwrap();
        record.last_attempt_at_unix -= REPORT_INTERVAL.as_secs();
        write_record(config, &record).unwrap();
    }

    // ---------------------------------------------------------- sending ---

    #[test]
    fn a_report_carries_the_state_and_the_new_lines_with_the_sync_token() {
        let server = server_with(vec![stored()]);
        let (dir, config) = config_for(&server, "diagnostics-send");
        save_a_sync(&config, "a377aa94");

        assert_eq!(send(&config), Sent::Stored(1));

        let received = server.received();
        let request = received.last().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/diagnostics");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer sync-token-value")
        );
        assert_eq!(request.header("content-type"), Some("application/json"));
        let body = &reports(&server)[0];
        assert_eq!(body["schema"], 1);
        assert_eq!(
            body["state"]["software"]["version"],
            selfupdate::CURRENT_VERSION
        );
        assert_eq!(body["state"]["outbox"]["waiting"], 0);
        assert_eq!(body["events"].as_array().unwrap().len(), 1);
        assert_eq!(body["events"][0]["code"], "content.up_to_date");
        assert_eq!(body["events"][0]["hash"], "a377aa94");
        // One token request, and one report: the token of the run serves.
        assert_eq!(received.len(), 2);

        let record = read_record(&config).unwrap();
        assert!(record.last_report_at_unix.is_some());
        assert_eq!(
            record.sent_through.as_deref(),
            body["events"][0]["id"].as_str()
        );
        assert!(!outbox::temporary_path(&config.report_record_file()).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_report_goes_at_most_once_in_the_interval_and_sends_a_line_once() {
        let server = server_with(vec![stored()]);
        let (dir, config) = config_for(&server, "diagnostics-interval");
        save_a_sync(&config, "a377aa94");
        assert_eq!(send(&config), Sent::Stored(1));

        save_a_sync(&config, "b488bb05");
        assert_eq!(send(&config), Sent::NotDue);
        assert_eq!(reports(&server).len(), 1);

        pass_the_interval(&config);
        assert_eq!(send(&config), Sent::Stored(1));
        let second = &reports(&server)[1];
        assert_eq!(second["events"].as_array().unwrap().len(), 1);
        assert_eq!(second["events"][0]["hash"], "b488bb05");

        // With no new line, the state goes alone.
        pass_the_interval(&config);
        assert_eq!(send(&config), Sent::Stored(0));
        assert_eq!(reports(&server)[2]["events"].as_array().unwrap().len(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_that_worked_makes_the_next_report_due() {
        let server = server_with(vec![stored()]);
        let (dir, config) = config_for(&server, "diagnostics-due");
        // With no record there is nothing to change, and no file appears.
        make_due(&config);
        assert!(read_record(&config).is_none());

        save_a_sync(&config, "a377aa94");
        assert_eq!(send(&config), Sent::Stored(1));
        assert_eq!(send(&config), Sent::NotDue);
        let before = read_record(&config).unwrap();

        make_due(&config);

        let after = read_record(&config).unwrap();
        assert_eq!(after.sent_through, before.sent_through, "the cursor stays");
        assert_eq!(after.last_report_at_unix, before.last_report_at_unix);
        // The report is due 90 seconds from now, and not at once: the agent
        // that link loads runs a sync a few seconds later.
        // A second can pass between the report and this call.
        let moved = before.last_attempt_at_unix - after.last_attempt_at_unix;
        let whole = REPORT_INTERVAL.as_secs() - WAIT_AFTER_LINK.as_secs();
        assert!((whole - 5..=whole).contains(&moved), "moved by {moved}");
        assert_eq!(send(&config), Sent::NotDue);
        let mut later = after.clone();
        later.last_attempt_at_unix -= WAIT_AFTER_LINK.as_secs();
        write_record(&config, &later).unwrap();
        assert_eq!(send(&config), Sent::Stored(0));

        // A report that is due already is not made to wait.
        let mut old = read_record(&config).unwrap();
        old.last_attempt_at_unix = 1_000;
        write_record(&config, &old).unwrap();
        make_due(&config);
        assert_eq!(read_record(&config).unwrap().last_attempt_at_unix, 1_000);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_server_without_the_route_keeps_the_lines_for_a_later_report() {
        // The test server answers 404 for a route that it does not have, as
        // a server older than this route does.
        let server = server_with(Vec::new());
        let (dir, config) = config_for(&server, "diagnostics-old-server");
        save_a_sync(&config, "a377aa94");

        assert_eq!(send(&config), Sent::Failed);

        let record = read_record(&config).unwrap();
        assert_eq!(record.last_report_at_unix, None);
        assert_eq!(record.sent_through, None);
        assert!(record.last_attempt_at_unix > 0);
        assert_eq!(read_log(&config.run_log_file()).len(), 1);
        // The next try waits for the interval too.
        assert_eq!(send(&config), Sent::NotDue);
        assert_eq!(reports(&server).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_answer_but_a_success_leaves_the_lines_unsent() {
        for status in [400, 401, 403, 413, 429, 500] {
            let server = server_with(vec![
                Route::post("/diagnostics", r#"{"error":"no"}"#).status(status),
            ]);
            let (dir, config) = config_for(&server, "diagnostics-refused");
            save_a_sync(&config, "a377aa94");

            assert_eq!(send(&config), Sent::Failed, "{status}");
            assert_eq!(read_record(&config).unwrap().sent_through, None);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_server_that_cannot_be_reached_fails_the_report_and_nothing_else() {
        let server = server_with(Vec::new());
        let dir = temp_dir("diagnostics-unreachable");
        // The token comes from the live server, and the report goes nowhere.
        let config = Config::for_test_with_credentials(
            &dir,
            &crate::testutil::closed_port_base(),
            &server.base(),
        );
        auth::bearer(&config, auth::SCOPE_SYNC).unwrap();
        save_a_sync(&config, "a377aa94");

        assert_eq!(send(&config), Sent::Failed);
        assert_eq!(read_log(&config.run_log_file()).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_run_that_received_no_sync_token_makes_no_request() {
        let server = server_with(vec![stored()]);
        let dir = temp_dir("diagnostics-no-token");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        save_a_sync(&config, "a377aa94");

        assert_eq!(send(&config), Sent::NoToken);
        // The same holds for a run with no credential at all.
        let bare = Config::for_test(&dir, &server.base());
        assert_eq!(send(&bare), Sent::NoToken);

        assert_eq!(server.received(), Vec::<crate::testutil::Received>::new());
        assert!(read_record(&config).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_held_lock_skips_the_report() {
        let server = server_with(vec![stored()]);
        let (dir, config) = config_for(&server, "diagnostics-lock");
        save_a_sync(&config, "a377aa94");
        let held = lock::acquire(&config.report_lock_file(), Duration::ZERO)
            .unwrap()
            .unwrap();

        assert_eq!(send(&config), Sent::Busy);

        assert_eq!(reports(&server), Vec::<serde_json::Value>::new());
        drop(held);
        assert_eq!(send(&config), Sent::Stored(1));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn more_lines_than_one_report_carries_go_with_the_next() {
        let server = server_with(vec![stored()]);
        let (dir, config) = config_for(&server, "diagnostics-backlog");
        let mut run = Run::new(Command::Sync);
        for _ in 0..MAX_EVENTS_PER_REPORT + 3 {
            run.content(&Ok(up_to_date("a377aa94")));
        }
        run.save(&config);

        assert_eq!(send(&config), Sent::Stored(MAX_EVENTS_PER_REPORT));
        pass_the_interval(&config);
        assert_eq!(send(&config), Sent::Stored(3));

        let sent = reports(&server);
        let first = sent[0]["events"].as_array().unwrap();
        let second = sent[1]["events"].as_array().unwrap();
        let log = read_log(&config.run_log_file());
        assert_eq!(first[0]["id"], log[0].id.as_str(), "the oldest go first");
        assert_eq!(
            second[0]["id"],
            log[MAX_EVENTS_PER_REPORT].id.as_str(),
            "no line goes twice"
        );
        let size = server
            .received()
            .iter()
            .map(|request| request.body.len())
            .max()
            .unwrap();
        assert!(size as u64 <= MAX_REPORT_BYTES, "a report of {size} bytes");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_report_holds_no_credential_no_path_and_nothing_of_a_note() {
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"sync-token-value"}"#),
            Route::token("outbox:write", r#"{"access_token":"write-token-value"}"#),
            Route::post(
                "/outbox/2026-09-30-riservata.md",
                r#"{"error":"the note names Operator Two"}"#,
            )
            .status(400),
            stored(),
        ]);
        let (dir, config) = config_for(&server, "diagnostics-private");
        // One note that the server refuses, and one that breaks a rule here.
        let private = "---\nkind: fact\ndomain: damac\n---\nIBAN IT60X0542811101000000123456\n";
        settled_note(&config, "2026-09-30-riservata.md", private);
        settled_note(
            &config,
            "2026-09-30-segreto.md",
            "---\nkind: parola-segreta\ndomain: damac\n---\nTesto riservato.\n",
        );
        fs::write(config.operator_file(), "operator-one\n").unwrap();
        // A file that push does not read as a note: only its count may leave.
        fs::write(
            config.outbox_dir().join("preventivo-cliente-nascosto.txt"),
            "Testo riservato.\n",
        )
        .unwrap();
        let mut run = Run::new(Command::Sync);
        run.content(&Err(SyncError::Remote(RemoteError::Request {
            action: "read",
            url: format!("{}/content/latest with the-client-secret", server.base()),
            reason: RequestError::TimedOut,
        })));
        run.pushed(&outbox::push(&config, &quiet));
        run.save(&config);

        assert_eq!(send(&config), Sent::Stored(3));

        let request = server
            .received()
            .into_iter()
            .find(|request| request.path == "/diagnostics")
            .unwrap();
        let body = String::from_utf8(request.body).unwrap();
        let root = dir.display().to_string();
        let base = server.base();
        for private in [
            "the-client-id",
            "the-client-secret",
            "sync-token-value",
            "write-token-value",
            "riservata",
            "segreto",
            "parola-segreta",
            "IT60X0542811101000000123456",
            "Operator Two",
            "operator-one",
            "Testo",
            "preventivo",
            "nascosto",
            root.as_str(),
            base.as_str(),
            "127.0.0.1",
            "://",
        ] {
            assert!(!body.contains(private), "the report holds {private:?}");
        }
        // The run log on the disk holds none of them either.
        let log = fs::read_to_string(config.run_log_file()).unwrap();
        for private in ["the-client-secret", "parola-segreta", "Operator Two", "://"] {
            assert!(!log.contains(private), "the run log holds {private:?}");
        }
        // What it does hold: the rule of each refusal, as a word.
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let rules: Vec<&str> = json["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|event| event["rule"].as_str())
            .collect();
        assert_eq!(rules, ["kind", "server"]);
        assert_eq!(json["state"]["outbox"]["rejected"], 2);
        assert_eq!(json["state"]["outbox"]["ignored"], 1);
        assert_eq!(json["state"]["outbox"]["operator"], true);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_report_never_passes_its_size() {
        let dir = temp_dir("diagnostics-size");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        // The longest event that the rules allow.
        let mut event = Event::new(Command::SelfUpdate, Code::ContentUnreachable);
        event.cause = Some(Cause::Unreachable);
        event.status = Some(599);
        event.rule = Some(Rule::Frontmatter);
        event.count = Some(MAX_COUNT);
        event.hash = Some("a377aa94".into());
        event.version = Some("99999.99999.99999.99999-abcdefghijklmnop".into());
        assert!(event.is_valid());
        assert!(serde_json::to_string(&event).unwrap().len() <= MAX_LINE_BYTES);
        let events = vec![event; MAX_EVENTS_PER_REPORT];

        let (body, count) = render(&state(&config), &events).unwrap();

        assert!(body.len() as u64 <= MAX_REPORT_BYTES);
        assert_eq!(count, MAX_EVENTS_PER_REPORT, "a full report fits whole");
        fs::remove_dir_all(&dir).unwrap();
    }
}
