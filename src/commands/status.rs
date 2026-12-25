// SPDX-License-Identifier: GPL-3.0-or-later

//! The `status` command and the lines it prints about this machine.

use std::path::Path;

use crate::cause::chain;
use crate::config::{self, Config};
use crate::diagnostics;
use crate::outbox;
use crate::remote;
use crate::secretstore;
use crate::selfupdate;
use crate::signature;
use crate::state;

use super::output;

/// Prints where brainmaker lives, what content it holds, and what it can reach.
pub(crate) fn status(config: &Config) {
    let installed = state::read(&config.state_file());
    let content_dir = config.content_dir();

    print_installation(config, installed.as_ref(), &content_dir);
    print_latest_content(config, installed.as_ref(), &content_dir);
    print_software_update(config);
    print_outbox_state(config);
}

/// Prints the paths, settings, and installed content that `status` shows.
fn print_installation(config: &Config, installed: Option<&state::State>, content_dir: &Path) {
    output::line(format_args!("root      {}", config.root().display()));
    output::line(format_args!("content   {}", content_dir.display()));
    output::line(format_args!("store     {}", config.store_path().display()));
    output::line(format_args!(
        "settings  {}",
        match config.source() {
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
        }
    ));
    output::line(format_args!("api base  {}", config.base_url()));
    output::line(format_args!("token url {}", config.token_url_summary()));
    output::line(format_args!("auth      {}", config.credentials_summary()));
    output::line(format_args!("key       {}", secretstore::key_class()));
    output::line(format_args!("binding   {}", secretstore::binding().name()));
    // Both counts on one line. A second row would need its own label, and
    // "content" already names the content directory above, while any longer
    // label would not fit the column every other value starts at.
    output::line(format_args!(
        "signing   {} trusted software key(s), {} trusted content key(s), {} trusted removal \
         key(s)",
        signature::key_count(),
        signature::content_key_count(),
        signature::removal_key_count()
    ));
    output::line(format_args!(
        "installed {}",
        installed.map_or("<none>", |state| state.hash.as_str())
    ));
    output::line(format_args!(
        "present   {}",
        if content_dir.is_dir() { "yes" } else { "no" }
    ));
}

/// Prints the latest content hash and state that `status` shows.
fn print_latest_content(config: &Config, installed: Option<&state::State>, content_dir: &Path) {
    // `status` changes nothing, so an unreachable server is a value here, not
    // an exit. The software rows take the same view.
    match remote::latest_release(config, &outbox::report_headers(config)) {
        // `status` changes nothing, so it only says that the order waits.
        Ok(remote::Latest::Removal(_)) => {
            output::line(format_args!("latest    <none>"));
            output::line(format_args!(
                "state     the administrator ordered the removal of brainmaker; the next sync \
                 removes it from this machine"
            ));
        }
        Ok(remote::Latest::Release(release)) => {
            let latest = release.hash;
            output::line(format_args!("latest    {latest}"));
            output::line(format_args!(
                "state     {}",
                match installed {
                    Some(s) if s.hash == latest && content_dir.is_dir() => "up to date",
                    Some(_) => "stale",
                    None => "not installed",
                }
            ));
        }
        Err(error) => {
            output::line(format_args!("latest    <unknown>"));
            output::line(format_args!("state     cannot check: {}", chain(&error)));
        }
    }
}

/// Prints the published software version and update row that `status` shows.
fn print_software_update(config: &Config) {
    output::line(format_args!("software  {}", selfupdate::CURRENT_VERSION));
    output::line(format_args!("platform  {}", selfupdate::platform_key()));
    match selfupdate::check(config) {
        Ok(selfupdate::Check::UpToDate { version, .. }) => {
            output::line(format_args!("published {version}"));
            output::line(format_args!("update    none"));
        }
        Ok(selfupdate::Check::Newer { latest, .. }) => {
            output::line(format_args!("published {latest}"));
            output::line(format_args!(
                "update    available; run {}",
                selfupdate::self_update_command()
            ));
        }
        Ok(selfupdate::Check::NewerElsewhere {
            latest, offered, ..
        }) => {
            output::line(format_args!("published {latest}"));
            output::line(format_args!(
                "update    not built for this platform; the manifest offers {}",
                offered.join(", ")
            ));
        }
        Err(error) => {
            output::line(format_args!("published <unknown>"));
            output::line(format_args!("update    cannot check: {}", chain(&error)));
        }
    }
}

/// Prints the operator, outbox, push, and report rows from the files.
fn print_outbox_state(config: &Config) {
    // From the files alone: the operator that the last sync wrote, and the
    // notes on this machine.
    output::line(format_args!(
        "operator  {}",
        outbox::read_operator(config).unwrap_or_else(|| "<none>".to_string())
    ));
    let counts = outbox::counts(config);
    output::line(format_args!(
        "outbox    {} waiting, {} rejected",
        counts.waiting, counts.rejected
    ));
    output::line(format_args!(
        "pushed    {}",
        outbox::read_push_state(config).map_or_else(
            || "<none>".to_string(),
            |state| age(state.last_push_at_unix)
        )
    ));
    output::line(format_args!(
        "reported  {}",
        diagnostics::read_record(config)
            .and_then(|record| record.last_report_at_unix)
            .map_or_else(|| "<none>".to_string(), age)
    ));
}

/// The age of a moment, in the largest whole unit: `2 days ago`.
fn age(at_unix: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    age_between(at_unix, now)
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
    use super::*;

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
