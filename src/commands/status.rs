// SPDX-License-Identifier: GPL-3.0-or-later

//! The `status` command: it collects one snapshot of this machine, and prints
//! it as lines or, with `--json`, as one document.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cause::chain;
use crate::cli::{Args, Flag};
use crate::config::{self, Config};
use crate::diagnostics;
use crate::outbox;
use crate::remote::{self, Latest};
use crate::secretstore;
use crate::selfupdate::{self, Check};
use crate::signature;
use crate::state;
use crate::sync;

use super::{CommandError, output};

mod document;
#[cfg(test)]
mod fixtures;

/// Prints where brainmaker lives, what content it holds, and what it can reach.
///
/// The output prints past `--quiet`. A server that cannot be reached is a value
/// in it, not an error.
pub(crate) fn status(config: &Config, args: &Args) -> Result<(), CommandError> {
    let snapshot = collect(config);
    if args.has(Flag::Json) {
        let document = document::Document::new(&snapshot, args.has(Flag::Endpoints));
        let line = serde_json::to_string(&document).map_err(CommandError::Json)?;
        output::document(&format!("{line}\n")).map_err(CommandError::Output)?;
    } else {
        print_text(&snapshot);
    }
    Ok(())
}

/// Every fact that `status` prints, read once, so that the lines and the
/// document cannot differ.
struct Snapshot {
    /// The one reading of the clock, before any request.
    now_unix: u64,
    root: PathBuf,
    content_dir: PathBuf,
    store_path: PathBuf,
    source: config::Source,
    api_base: String,
    token_url: Option<String>,
    has_credentials: bool,
    /// The words of the `auth` line, which hold the lengths of the credentials.
    credentials_summary: String,
    key_class: &'static str,
    binding: secretstore::Binding,
    software_keys: usize,
    content_keys: usize,
    removal_keys: usize,
    installed: Option<state::State>,
    /// True when `content/` is a directory.
    content_present: bool,
    /// What the server holds for this client, or why the check failed.
    latest: Result<Latest, String>,
    software_version: &'static str,
    platform: String,
    /// The answer of the software check, or why it failed.
    software: Result<Check, String>,
    /// The command that installs a newer build.
    update_command: String,
    operator: Option<String>,
    notes_waiting: usize,
    notes_rejected: usize,
    last_push_at_unix: Option<u64>,
    last_report_at_unix: Option<u64>,
}

/// What the installed content is, compared with what the server holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum ContentState {
    /// The two hashes match, and `content/` is a directory.
    UpToDate,
    /// The hashes differ, or they match and `content/` is missing.
    Stale,
    /// No hash is installed.
    NotInstalled,
    /// The server gave nothing that a key accepts.
    CannotCheck,
    /// `sync` refuses the release, because it is not newer than the installed
    /// one. The lines print it as stale.
    NotNewer,
    /// The server answered with a removal order that this client trusts.
    RemovalOrdered,
}

impl Snapshot {
    /// The state of the content. Both printers take it from here.
    fn content_state(&self) -> ContentState {
        let release = match &self.latest {
            Ok(Latest::Release(release)) => release,
            Ok(Latest::Removal(_)) => return ContentState::RemovalOrdered,
            Err(_) => return ContentState::CannotCheck,
        };
        match &self.installed {
            None => ContentState::NotInstalled,
            Some(held) if held.hash == release.hash => {
                if self.content_present {
                    ContentState::UpToDate
                } else {
                    ContentState::Stale
                }
            }
            Some(held) if sync::is_not_newer(held.sequence, release.sequence) => {
                ContentState::NotNewer
            }
            Some(_) => ContentState::Stale,
        }
    }
}

/// Reads every fact from the files and from the server. It changes nothing.
fn collect(config: &Config) -> Snapshot {
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let content_dir = config.content_dir();
    let notes = outbox::counts(config);
    Snapshot {
        now_unix,
        root: config.root().to_path_buf(),
        content_present: content_dir.is_dir(),
        content_dir,
        store_path: config.store_path(),
        source: config.source().clone(),
        api_base: config.base_url().to_string(),
        token_url: config.token_url(),
        has_credentials: config.credentials().is_some(),
        credentials_summary: config.credentials_summary(),
        key_class: secretstore::key_class(),
        binding: secretstore::binding(),
        software_keys: signature::key_count(),
        content_keys: signature::content_key_count(),
        removal_keys: signature::removal_key_count(),
        installed: state::read(&config.state_file()),
        // An unreachable server is a value here, not an exit. The software
        // check takes the same view.
        latest: remote::latest_release(config, &outbox::report_headers(config))
            .map_err(|error| chain(&error)),
        software_version: selfupdate::CURRENT_VERSION,
        platform: selfupdate::platform_key(),
        software: selfupdate::check(config).map_err(|error| chain(&error)),
        update_command: selfupdate::self_update_command(),
        // The file that the last sync wrote. No request asks for the name.
        operator: outbox::read_operator(config),
        notes_waiting: notes.waiting,
        notes_rejected: notes.rejected,
        last_push_at_unix: outbox::read_push_state(config).map(|state| state.last_push_at_unix),
        last_report_at_unix: diagnostics::read_record(config)
            .and_then(|record| record.last_report_at_unix),
    }
}

/// Prints the snapshot as lines for a person.
fn print_text(snapshot: &Snapshot) {
    for line in text_lines(snapshot) {
        output::line(format_args!("{line}"));
    }
}

/// The lines that `status` prints.
fn text_lines(snapshot: &Snapshot) -> Vec<String> {
    let mut lines = installation_lines(snapshot);
    lines.extend(latest_content_lines(snapshot));
    lines.extend(software_lines(snapshot));
    lines.extend(outbox_lines(snapshot));
    lines
}

/// The paths, settings, and installed content.
fn installation_lines(snapshot: &Snapshot) -> Vec<String> {
    let settings = match &snapshot.source {
        config::Source::Imported { from, removed } => format!(
            "imported from {} ({})",
            from.display(),
            if *removed {
                "the file was removed"
            } else {
                "the file is still there"
            }
        ),
        config::Source::Stored => "read from the sealed store".to_string(),
        config::Source::Environment => "read from the environment".to_string(),
    };
    let present = if snapshot.content_present {
        "yes"
    } else {
        "no"
    };
    vec![
        format!("root      {}", snapshot.root.display()),
        format!("content   {}", snapshot.content_dir.display()),
        format!("store     {}", snapshot.store_path.display()),
        format!("settings  {settings}"),
        format!("api base  {}", snapshot.api_base),
        format!(
            "token url {}",
            snapshot.token_url.as_deref().unwrap_or("<none>")
        ),
        format!("auth      {}", snapshot.credentials_summary),
        format!("key       {}", snapshot.key_class),
        format!("binding   {}", snapshot.binding.name()),
        // Every count on one line. A second row would need its own label, and
        // "content" already names the content directory above, while any longer
        // label would not fit the column every other value starts at.
        format!(
            "signing   {} trusted software key(s), {} trusted content key(s), {} trusted removal \
             key(s)",
            snapshot.software_keys, snapshot.content_keys, snapshot.removal_keys
        ),
        format!(
            "installed {}",
            snapshot
                .installed
                .as_ref()
                .map_or("<none>", |state| state.hash.as_str())
        ),
        format!("present   {present}"),
    ]
}

/// The latest content hash, and the state of the content.
fn latest_content_lines(snapshot: &Snapshot) -> [String; 2] {
    let (latest, reason) = match &snapshot.latest {
        Ok(Latest::Release(release)) => (release.hash.as_str(), ""),
        Ok(Latest::Removal(_)) => ("<none>", ""),
        Err(reason) => ("<unknown>", reason.as_str()),
    };
    let state = match snapshot.content_state() {
        ContentState::UpToDate => "up to date".to_string(),
        ContentState::Stale | ContentState::NotNewer => "stale".to_string(),
        ContentState::NotInstalled => "not installed".to_string(),
        ContentState::CannotCheck => format!("cannot check: {reason}"),
        // `status` changes nothing, so it only says that the order waits.
        ContentState::RemovalOrdered => "the administrator ordered the removal of brainmaker; the \
                                         next sync removes it from this machine"
            .to_string(),
    };
    [format!("latest    {latest}"), format!("state     {state}")]
}

/// The running and the published software version, and the update.
fn software_lines(snapshot: &Snapshot) -> [String; 4] {
    let (published, update) = match &snapshot.software {
        Ok(Check::UpToDate { version, .. }) => (version.as_str(), "none".to_string()),
        Ok(Check::Newer { latest, .. }) => (
            latest.as_str(),
            format!("available; run {}", snapshot.update_command),
        ),
        Ok(Check::NewerElsewhere {
            latest, offered, ..
        }) => (
            latest.as_str(),
            format!(
                "not built for this platform; the manifest offers {}",
                offered.join(", ")
            ),
        ),
        Err(reason) => ("<unknown>", format!("cannot check: {reason}")),
    };
    [
        format!("software  {}", snapshot.software_version),
        format!("platform  {}", snapshot.platform),
        format!("published {published}"),
        format!("update    {update}"),
    ]
}

/// The operator, the notes, and the last push and report.
fn outbox_lines(snapshot: &Snapshot) -> [String; 4] {
    let age = |at_unix: Option<u64>| {
        at_unix.map_or_else(
            || "<none>".to_string(),
            |at_unix| age_between(at_unix, snapshot.now_unix),
        )
    };
    [
        format!(
            "operator  {}",
            snapshot.operator.as_deref().unwrap_or("<none>")
        ),
        format!(
            "outbox    {} waiting, {} rejected",
            snapshot.notes_waiting, snapshot.notes_rejected
        ),
        format!("pushed    {}", age(snapshot.last_push_at_unix)),
        format!("reported  {}", age(snapshot.last_report_at_unix)),
    ]
}

/// The age of `at_unix` at `now_unix`, in the largest whole unit of seconds,
/// minutes, hours, or days. A moment after `now_unix` reads as `0 seconds
/// ago`.
fn age_between(at_unix: u64, now_unix: u64) -> String {
    let seconds = now_unix.saturating_sub(at_unix);
    let (count, unit) = match seconds {
        0..60 => (seconds, "second"),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

#[cfg(test)]
mod tests {
    use super::fixtures::{current, imported, removal_ordered, unreachable};
    use super::*;

    #[test]
    fn the_text_rows_stay_as_they_are() {
        const REASON: &str = "cannot read https://api.example.test/v1/brainmaker";
        let current_rows = [
            "root      /Users/you/.brainmaker",
            "content   /Users/you/.brainmaker/content",
            "store     /Users/you/.brainmaker/confidential/config.enc",
            "settings  read from the sealed store",
            "api base  https://api.example.test/v1/brainmaker",
            "token url https://api.example.test/swetsi/v1/oauth2/token",
            "auth      client-credentials grant, client id 13 characters, secret 17 characters",
            "key       release",
            "binding   machine identifier",
            "signing   1 trusted software key(s), 1 trusted content key(s), 1 trusted removal \
             key(s)",
            "installed a1b2c3d4",
            "present   yes",
            "latest    a1b2c3d4",
            "state     up to date",
            "software  0.1.6",
            "platform  darwin-arm64",
            "published 0.1.6",
            "update    none",
            "operator  an-operator",
            "outbox    2 waiting, 1 rejected",
            "pushed    2 days ago",
            "reported  30 minutes ago",
        ];
        // The rows of the current machine, with the rows of `changes` in place
        // of the ones that start with the same label.
        let with = |changes: &[&str]| -> Vec<String> {
            current_rows
                .iter()
                .map(|row| {
                    let changed = changes.iter().find(|change| change[..10] == row[..10]);
                    (*changed.unwrap_or(row)).to_string()
                })
                .collect()
        };

        assert_eq!(text_lines(&current()), with(&[]));
        assert_eq!(
            text_lines(&unreachable()),
            with(&[
                "token url <none>",
                "auth      absent",
                "binding   home directory path (weak)",
                "installed <none>",
                "present   no",
                "latest    <unknown>",
                &format!("state     cannot check: {REASON}/content/latest: the request timed out"),
                "published <unknown>",
                &format!(
                    "update    cannot check: {REASON}/software/brainmaker: the request timed out"
                ),
                "operator  <none>",
                "outbox    0 waiting, 0 rejected",
                "pushed    <none>",
                "reported  <none>",
            ])
        );
        assert_eq!(
            text_lines(&removal_ordered()),
            with(&[
                "latest    <none>",
                "state     the administrator ordered the removal of brainmaker; the next sync \
                 removes it from this machine",
                "published 9.9.9",
                "update    not built for this platform; the manifest offers linux-amd64, \
                 windows-amd64",
            ])
        );
        assert_eq!(
            text_lines(&imported()),
            with(&[
                "settings  imported from /Users/you/brainmaker.env (the file was removed)",
                "latest    e5f6a7b8",
                "state     stale",
                "published 9.9.9",
                "update    available; run /Users/you/brainmaker self-update",
            ])
        );
    }

    #[test]
    fn a_release_that_sync_refuses_reads_as_stale_in_the_text() {
        let mut snapshot = current();
        snapshot.latest = Ok(fixtures::release("e5f6a7b8", Some(1)));
        assert_eq!(snapshot.content_state(), ContentState::NotNewer);
        assert_eq!(
            latest_content_lines(&snapshot),
            ["latest    e5f6a7b8", "state     stale"]
        );
    }

    #[test]
    fn an_age_reads_in_its_largest_whole_unit() {
        assert_eq!(age_between(100, 100), "0 seconds ago");
        assert_eq!(age_between(100, 101), "1 second ago");
        assert_eq!(age_between(0, 59), "59 seconds ago");
        assert_eq!(age_between(0, 60), "1 minute ago");
        assert_eq!(age_between(0, 3599), "59 minutes ago");
        assert_eq!(age_between(0, 7199), "1 hour ago");
        assert_eq!(age_between(0, 7200), "2 hours ago");
        assert_eq!(age_between(0, 2 * 86400 + 5), "2 days ago");
        assert_eq!(age_between(200, 100), "0 seconds ago");
    }
}
