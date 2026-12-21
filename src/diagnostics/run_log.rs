// SPDX-License-Identifier: GPL-3.0-or-later

//! The run log: the lines that one command writes about what it did, and the
//! file that holds them. A cut keeps the log to its newest part, and a line is
//! read as an event only when it passes the rules of an event.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::cause::{self, Fault};
use crate::config::Config;
use crate::outbox::{self, OutboxError, Rule};
use crate::sync::{self, SyncError};

use super::event::{Code, Command, Event};
use super::report::MAX_EVENTS_PER_REPORT;

/// Size at which the run log is cut.
const MAX_LOG_BYTES: u64 = 256 * 1024;

/// Size of the newest part of the run log that a cut keeps.
const KEPT_LOG_BYTES: usize = 128 * 1024;

/// Longest line of the run log that is read as an event.
pub(super) const MAX_LINE_BYTES: usize = 512;

/// The lines that one run of one command adds to the run log.
///
/// `main.rs` gives each step's result to this value, and saves it once the
/// steps ran. A step that worked and changed nothing leaves no line, except
/// the content step, so that every `sync` leaves one.
#[derive(Debug)]
pub struct Run {
    command: Command,
    events: Vec<Event>,
}

impl Run {
    pub fn new(command: Command) -> Self {
        Self {
            command,
            events: Vec::new(),
        }
    }

    fn add(&mut self, code: Code) -> &mut Event {
        self.events.push(Event::new(self.command, code));
        let last = self.events.len() - 1;
        &mut self.events[last]
    }

    /// True when the run has no line yet.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// The content step of `sync`.
    pub fn content(&mut self, result: &Result<sync::Outcome, SyncError>) {
        match result {
            Ok(sync::Outcome::UpToDate { hash }) => self.add(Code::ContentUpToDate).hash(hash),
            Ok(sync::Outcome::Updated { hash, .. }) => self.add(Code::ContentUpdated).hash(hash),
            Ok(sync::Outcome::Unreachable { hash, failure, .. }) => self
                .add(Code::ContentUnreachable)
                .hash(hash)
                .failure(*failure),
            Ok(sync::Outcome::Busy { hash }) => self.add(Code::ContentBusy).hash(hash),
            // The run log goes with the removal, so the order leaves no line.
            // The removal report says what happened.
            Ok(sync::Outcome::Removal(_)) => return,
            Err(error) => self.add(Code::ContentFailed).failure(cause::of(error)),
        };
    }

    /// The `whoami` step. Only a failure leaves a line.
    pub fn operator<T>(&mut self, result: &Result<T, OutboxError>) {
        if let Err(error) = result {
            self.add(Code::OperatorFailed).failure(cause::of(error));
        }
    }

    /// The push step: one line for the notes sent, one for each rule that a
    /// note broke, one for the notes that wait, and one for a stop.
    ///
    /// The reason text of a rejected note can quote the note, so the line
    /// holds the rule as a word and the count, and nothing else.
    pub fn pushed(&mut self, result: &Result<outbox::Pushed, OutboxError>) {
        let pushed = match result {
            Ok(pushed) => pushed,
            Err(error) => {
                self.add(Code::PushFailed).failure(cause::of(error));
                return;
            }
        };
        if pushed.busy {
            self.add(Code::PushBusy);
            return;
        }
        if !pushed.sent.is_empty() {
            self.add(Code::PushSent).count(pushed.sent.len());
        }
        let mut by_rule: BTreeMap<Rule, usize> = BTreeMap::new();
        for rejected in &pushed.rejected {
            *by_rule.entry(rejected.rule).or_default() += 1;
        }
        for (rule, count) in by_rule {
            self.add(Code::PushRejected).rule(rule).count(count);
        }
        if pushed.settling > 0 {
            self.add(Code::PushSettling).count(pushed.settling);
        }
        if let Some(failure) = pushed.failure {
            self.add(Code::PushStopped).failure(failure);
        }
    }

    /// A step that worked, and that has nothing more to say.
    pub fn did(&mut self, code: Code) {
        self.add(code);
    }

    /// A step of `self-update`, with the version that it names.
    pub fn did_for(&mut self, code: Code, version: &str) {
        self.add(code).version(version);
    }

    /// A step that failed, with the cause of `error` as a word.
    pub fn failed<'a>(&mut self, code: Code, error: impl Into<Fault<'a>>) {
        self.add(code).failure(cause::of(error));
    }

    /// Appends the lines of this run to the run log.
    ///
    /// A failure to write changes nothing else: the log is a record for the
    /// admin, and no step of any command reads it. A root that does not exist
    /// gets no log, because nothing is installed there.
    pub fn save(self, config: &Config) {
        if self.events.is_empty() || !config.root().is_dir() {
            return;
        }
        let _ = append(&config.run_log_file(), &self.events);
    }
}

/// Appends `events` to the log at `path`, and cuts the log when it passed its
/// size.
fn append(path: &Path, events: &[Event]) -> std::io::Result<()> {
    // A link in place of the log would send these lines into another file.
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
        return Err(std::io::Error::other("the run log is not a regular file"));
    }
    let mut lines = String::new();
    for event in events.iter().filter(|event| event.is_valid()) {
        lines.push_str(&serde_json::to_string(event)?);
        lines.push('\n');
    }
    // One write for all the lines of a run, so that the lines of two runs at
    // the same time do not mix.
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(lines.as_bytes())?;
    drop(file);
    cut(path)
}

/// Cuts the log to its newest [`KEPT_LOG_BYTES`], at the start of a line,
/// once it is larger than [`MAX_LOG_BYTES`].
///
/// The newest part goes to a temporary file, which is renamed over the log. A
/// line that another run appends between the read and the rename is lost.
fn cut(path: &Path) -> std::io::Result<()> {
    let size = fs::metadata(path)?.len();
    if size <= MAX_LOG_BYTES {
        return Ok(());
    }
    // Only the part that stays is read, whatever the size of the file.
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(size - KEPT_LOG_BYTES as u64))?;
    let mut tail = Vec::new();
    file.take(KEPT_LOG_BYTES as u64).read_to_end(&mut tail)?;
    // The first line of the tail may be half a line, so the part that stays
    // starts after the next line break.
    let start = tail
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(tail.len(), |offset| offset + 1);
    let temp = outbox::temporary_path(path);
    fs::write(&temp, &tail[start..])?;
    fs::rename(&temp, path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Reads the run log, and returns the lines that are events, oldest first.
///
/// The entry must be a regular file, and never a symbolic link: a link could
/// name any file that the user can read. Every line is parsed and checked, so
/// a line that is not an event of this program is not returned, whatever it
/// holds.
pub(super) fn read_log(path: &Path) -> Vec<Event> {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Vec::new();
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    // The file that opened must be a regular file too.
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    // A cut keeps the log under this size, so a larger file is not this
    // program's log, and its end is not read.
    if file
        .take(2 * MAX_LOG_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Vec::new();
    }
    bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty() && line.len() <= MAX_LINE_BYTES)
        .filter_map(|line| serde_json::from_slice::<Event>(line).ok())
        .filter(Event::is_valid)
        .collect()
}

/// The events after the one with the id `sent_through`, oldest first, and at
/// most [`MAX_EVENTS_PER_REPORT`] of them.
///
/// When no event has that id, because a cut removed it, every event counts as
/// new. The server stores an event once, so a repeat does no harm.
pub(super) fn unsent(events: Vec<Event>, sent_through: Option<&str>) -> Vec<Event> {
    let start = sent_through
        .and_then(|id| events.iter().rposition(|event| event.id == id))
        .map_or(0, |index| index + 1);
    events
        .into_iter()
        .skip(start)
        .take(MAX_EVENTS_PER_REPORT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::cause::{Cause, Failure};
    use crate::diagnostics::MAX_COUNT;
    use crate::diagnostics::event::word;
    use crate::diagnostics::fixtures::{save_a_sync, up_to_date};
    use crate::diagnostics::report::MAX_EVENTS_PER_REPORT;
    use crate::outbox::Rule;
    use crate::remote::{RemoteError, RequestError};
    use crate::signature;
    use crate::testutil::temp_dir;

    // ---------------------------------------------------------- events ---

    #[test]
    fn the_content_step_leaves_one_line_with_its_outcome() {
        let failure = Failure {
            cause: Cause::Http,
            status: Some(503),
        };
        for (result, code, hash, cause, status) in [
            (
                Ok(up_to_date("a377aa94")),
                "content.up_to_date",
                Some("a377aa94"),
                None,
                None,
            ),
            (
                Ok(sync::Outcome::Unreachable {
                    hash: "a377aa94".into(),
                    error: "cannot read https://api.example.test/x: HTTP 503".into(),
                    failure,
                }),
                "content.unreachable",
                Some("a377aa94"),
                Some("http"),
                Some(503),
            ),
            (
                Ok(sync::Outcome::Busy {
                    hash: "a377aa94".into(),
                }),
                "content.busy",
                Some("a377aa94"),
                None,
                None,
            ),
            (
                Err(SyncError::Remote(RemoteError::Untrusted {
                    url: "the route".into(),
                    source: signature::verify_content(b"payload", &"0".repeat(128)).unwrap_err(),
                })),
                "content.failed",
                None,
                Some("signature"),
                None,
            ),
            (
                Err(SyncError::Busy {
                    root: "/Users/gabriele/.brainmaker".into(),
                }),
                "content.failed",
                None,
                Some("other"),
                None,
            ),
        ] {
            let mut run = Run::new(Command::Sync);
            run.content(&result);
            assert_eq!(run.events.len(), 1);
            let line = serde_json::to_value(&run.events[0]).unwrap();
            assert_eq!(line["command"], "sync");
            assert_eq!(line["code"], code);
            assert_eq!(line["hash"].as_str(), hash, "{code}");
            assert_eq!(line["cause"].as_str(), cause, "{code}");
            assert_eq!(line["status"].as_u64(), status, "{code}");
            assert!(run.events[0].is_valid());
        }
    }

    #[test]
    fn an_event_takes_no_value_that_breaks_its_rule() {
        let mut run = Run::new(Command::SelfUpdate);
        run.did_for(Code::UpdateInstalled, "0.1.9 and a secret");
        run.add(Code::ContentUpdated).hash("../../etc");
        run.add(Code::ContentUpdated).hash("A377AA94");
        run.add(Code::PushSent).count(usize::MAX);
        run.add(Code::PushStopped).failure(Failure {
            cause: Cause::Http,
            status: Some(99),
        });

        assert_eq!(run.events[0].version, None);
        assert_eq!(run.events[1].hash, None);
        assert_eq!(run.events[2].hash, None);
        assert_eq!(run.events[3].count, Some(MAX_COUNT));
        assert_eq!(run.events[4].status, None);
        assert!(run.events.iter().all(Event::is_valid));
        // A value that reached an event some other way fails the check.
        let mut bad = Event::new(Command::Sync, Code::ContentUpdated);
        bad.hash = Some("not-a-hash".into());
        assert!(!bad.is_valid());
        let mut bad = Event::new(Command::Sync, Code::ContentUpdated);
        bad.id = "an id of a wrong shape".into();
        assert!(!bad.is_valid());
        let mut bad = Event::new(Command::Sync, Code::ContentUpdated);
        bad.at_unix = 12;
        assert!(!bad.is_valid());
    }

    #[test]
    fn the_push_step_leaves_one_line_for_each_rule_and_never_a_reason() {
        let rejected = |name: &str, rule| outbox::Rejected {
            name: name.to_string(),
            reason: "the kind \"the text of the note\" is not one of fact".to_string(),
            rule,
        };
        let pushed = outbox::Pushed {
            sent: vec![PathBuf::from("a"), PathBuf::from("b")],
            rejected: vec![
                rejected("2026-09-30-a.md", Rule::Kind),
                rejected("2026-09-30-b.md", Rule::Frontmatter),
                rejected("2026-09-30-c.md", Rule::Kind),
            ],
            settling: 1,
            stopped: Some("the server answered HTTP 429: slow down".to_string()),
            failure: Some(Failure {
                cause: Cause::Http,
                status: Some(429),
            }),
            busy: false,
        };
        let mut run = Run::new(Command::Push);
        run.pushed(&Ok(pushed));

        let lines: Vec<serde_json::Value> = run
            .events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect();
        let short: Vec<String> = lines
            .iter()
            .map(|line| {
                format!(
                    "{} {} {} {}",
                    line["code"].as_str().unwrap(),
                    line["rule"].as_str().unwrap_or("-"),
                    line["count"],
                    line["status"]
                )
            })
            .collect();
        assert_eq!(
            short,
            [
                "push.sent - 2 null",
                "push.rejected frontmatter 1 null",
                "push.rejected kind 2 null",
                "push.settling - 1 null",
                "push.stopped - null 429",
            ]
        );
        let text = serde_json::to_string(&lines).unwrap();
        assert!(!text.contains("the text of the note"), "{text}");
        assert!(!text.contains("2026-09-30-a"), "{text}");
        assert!(!text.contains("slow down"), "{text}");

        let mut run = Run::new(Command::Push);
        run.pushed(&Ok(outbox::Pushed::default()));
        assert!(run.is_empty(), "a push with nothing to do leaves no line");
        run.pushed(&Ok(outbox::Pushed {
            busy: true,
            ..outbox::Pushed::default()
        }));
        run.pushed(&Err(OutboxError::NoFileName));
        run.operator(&Ok(()));
        run.operator::<()>(&Err(OutboxError::Remote(RemoteError::Request {
            action: "read",
            url: "the route".into(),
            reason: RequestError::TimedOut,
        })));
        let codes: Vec<String> = run.events.iter().map(|event| word(&event.code)).collect();
        assert_eq!(codes, ["push.busy", "push.failed", "operator.failed"]);
        assert_eq!(run.events[2].cause, Some(Cause::Unreachable));
    }

    // --------------------------------------------------------- the log ---

    #[test]
    fn a_run_appends_its_lines_and_a_root_that_is_absent_gets_none() {
        let dir = temp_dir("diagnostics-append");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        save_a_sync(&config, "a377aa94");
        let mut run = Run::new(Command::SelfUpdate);
        run.did_for(Code::UpdateCurrent, "0.1.9");
        run.did(Code::LinkDone);
        run.save(&config);
        Run::new(Command::Push).save(&config);

        let text = fs::read_to_string(config.run_log_file()).unwrap();
        assert_eq!(text.lines().count(), 3);
        let events = read_log(&config.run_log_file());
        let codes: Vec<String> = events.iter().map(|event| word(&event.code)).collect();
        assert_eq!(codes, ["content.up_to_date", "update.current", "link.done"]);
        assert_eq!(events[1].version.as_deref(), Some("0.1.9"));
        assert_eq!(events[1].command, Command::SelfUpdate);

        let absent = Config::for_test(&dir.join("absent"), "http://127.0.0.1:9");
        save_a_sync(&absent, "a377aa94");
        assert!(!dir.join("absent").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_line_that_is_not_an_event_of_this_program_is_not_read() {
        let dir = temp_dir("diagnostics-foreign");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        save_a_sync(&config, "a377aa94");
        let good = fs::read_to_string(config.run_log_file()).unwrap();
        let id = &read_log(&config.run_log_file())[0].id;
        let long = format!(
            r#"{{"id":"{id}","at_unix":1790683100,"command":"sync","code":"push.sent","version":"{}"}}"#,
            "9".repeat(600)
        );
        let foreign = [
            "SWETSI_CLIENT_SECRET=the-client-secret",
            "---\nkind: fact\ndomain: damac\n---\nThe text of a note.",
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"content.updated","note":"a free text"}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"a code that is a sentence"}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"rm -rf","code":"content.updated"}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"content.updated","hash":"the-secret"}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"push.stopped","cause":"the server said no"}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"push.rejected","rule":"the kind \"x\""}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"push.sent","count":100001}"#,
            r#"{"id":"0123456789abcdef","at_unix":1790683100,"command":"sync","code":"push.stopped","status":"403 Forbidden"}"#,
            r#"{"id":"token eyJhbGciOi","at_unix":1790683100,"command":"sync","code":"content.updated"}"#,
            r#"{"id":"0123456789abcdef","at_unix":"yesterday","command":"sync","code":"content.updated"}"#,
            long.as_str(),
            "not json at all",
        ];
        fs::write(
            config.run_log_file(),
            format!("{}\n{good}", foreign.join("\n")),
        )
        .unwrap();

        let events = read_log(&config.run_log_file());

        assert_eq!(events.len(), 1, "got {events:?}");
        assert_eq!(&events[0].id, id);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_run_log_is_neither_read_nor_written() {
        let dir = temp_dir("diagnostics-link");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        save_a_sync(&config, "a377aa94");
        let elsewhere = dir.join("elsewhere.jsonl");
        fs::rename(config.run_log_file(), &elsewhere).unwrap();
        let before = fs::read_to_string(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, config.run_log_file()).unwrap();

        assert_eq!(read_log(&config.run_log_file()), Vec::<Event>::new());
        save_a_sync(&config, "a377aa94");

        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), before);
        assert_eq!(read_log(&elsewhere).len(), 1, "the file itself is a log");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_run_log_is_cut_to_its_newest_lines() {
        let dir = temp_dir("diagnostics-cut");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        let path = config.run_log_file();
        save_a_sync(&config, "a377aa94");
        let line = fs::read_to_string(&path).unwrap();
        // One line under the size: nothing is cut.
        let lines = (usize::try_from(MAX_LOG_BYTES).unwrap_or(usize::MAX) / line.len()) - 1;
        fs::write(&path, line.repeat(lines)).unwrap();
        save_a_sync(&config, "a377aa94");
        assert_eq!(read_log(&path).len(), lines + 1);

        // The line that passes the size cuts the log.
        save_a_sync(&config, "b488bb05");

        let size = usize::try_from(fs::metadata(&path).unwrap().len()).unwrap_or(usize::MAX);
        assert!(size <= KEPT_LOG_BYTES, "the log holds {size} bytes");
        assert!(size > KEPT_LOG_BYTES - 2 * line.len());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("{\"id\""), "the cut is at a line start");
        let events = read_log(&path);
        assert_eq!(events.len(), text.lines().count(), "every line is whole");
        assert_eq!(events.last().unwrap().hash.as_deref(), Some("b488bb05"));
        assert!(!outbox::temporary_path(&path).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_lines_after_the_last_one_sent_are_new() {
        let event = |id: &str| {
            let mut event = Event::new(Command::Sync, Code::ContentUpToDate);
            event.id = id.to_string();
            event
        };
        let ids = |events: Vec<Event>| -> Vec<String> {
            events.into_iter().map(|event| event.id).collect()
        };
        let log = || vec![event("a"), event("b"), event("c")];
        assert_eq!(ids(unsent(log(), None)), ["a", "b", "c"]);
        assert_eq!(ids(unsent(log(), Some("a"))), ["b", "c"]);
        assert_eq!(ids(unsent(log(), Some("c"))), Vec::<String>::new());
        // A cut removed the line: every line is new again.
        assert_eq!(ids(unsent(log(), Some("gone"))), ["a", "b", "c"]);
        // The oldest lines go first, and the rest waits.
        let many: Vec<Event> = (0..MAX_EVENTS_PER_REPORT + 5)
            .map(|n| event(&n.to_string()))
            .collect();
        let first = unsent(many, None);
        assert_eq!(first.len(), MAX_EVENTS_PER_REPORT);
        assert_eq!(first[0].id, "0");
    }
}
