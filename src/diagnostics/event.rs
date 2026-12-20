// SPDX-License-Identifier: GPL-3.0-or-later

//! The words, the value rules, and the event that one line of the run log
//! holds. Every value that a report carries is checked against these rules.

use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};

use crate::cause::{Cause, Failure};
use crate::outbox::Rule;

use super::{MAX_COUNT, bounded, is_time, now_unix};

// ------------------------------------------------------------- the words ---

/// The command that wrote a line of the run log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    #[serde(rename = "sync")]
    Sync,
    #[serde(rename = "push")]
    Push,
    #[serde(rename = "self-update")]
    SelfUpdate,
    #[serde(rename = "link")]
    Link,
    #[serde(rename = "unlink")]
    Unlink,
}

/// What a run did, as one word from a fixed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Code {
    /// The installed content is the release that the server offers.
    #[serde(rename = "content.up_to_date")]
    ContentUpToDate,
    /// The run installed a release.
    #[serde(rename = "content.updated")]
    ContentUpdated,
    /// The release could not be read, and the installed content stays.
    #[serde(rename = "content.unreachable")]
    ContentUnreachable,
    /// Another run was installing, and the installed content stays.
    #[serde(rename = "content.busy")]
    ContentBusy,
    /// The content step failed.
    #[serde(rename = "content.failed")]
    ContentFailed,
    /// The server did not answer which operator this client belongs to.
    #[serde(rename = "operator.failed")]
    OperatorFailed,
    /// The server holds `count` more notes.
    #[serde(rename = "push.sent")]
    PushSent,
    /// `count` notes broke `rule`, and moved to `rejected/`.
    #[serde(rename = "push.rejected")]
    PushRejected,
    /// `count` notes changed in the last 60 seconds, and wait for the next run.
    #[serde(rename = "push.settling")]
    PushSettling,
    /// The push stopped, and the notes that were not sent stay.
    #[serde(rename = "push.stopped")]
    PushStopped,
    /// Another run was sending the notes.
    #[serde(rename = "push.busy")]
    PushBusy,
    /// The push failed on this machine, before or after a request.
    #[serde(rename = "push.failed")]
    PushFailed,
    /// This program is the newest published build.
    #[serde(rename = "update.current")]
    UpdateCurrent,
    /// A newer build is published, and `--check` installed nothing.
    #[serde(rename = "update.available")]
    UpdateAvailable,
    /// The run installed the build `version`.
    #[serde(rename = "update.installed")]
    UpdateInstalled,
    /// `version` is published, with no build for this platform.
    #[serde(rename = "update.no_build")]
    UpdateNoBuild,
    /// `self-update` failed.
    #[serde(rename = "update.failed")]
    UpdateFailed,
    /// `link` ran to its end.
    #[serde(rename = "link.done")]
    LinkDone,
    /// `link` failed.
    #[serde(rename = "link.failed")]
    LinkFailed,
    /// `unlink` ran to its end.
    #[serde(rename = "unlink.done")]
    UnlinkDone,
    /// `unlink` failed.
    #[serde(rename = "unlink.failed")]
    UnlinkFailed,
}

/// Whether the hourly agent of this machine has its definition file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    Present,
    Absent,
    /// This system has no agent.
    None,
}

/// The word that `value` is written as, such as `content.updated`.
pub fn word<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => word,
        _ => String::new(),
    }
}

// ------------------------------------------------------------- the rules ---

/// True for 16 lowercase hexadecimal characters: the id of an event.
fn is_event_id(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(is_lower_hex)
}

/// True for 8 lowercase hexadecimal characters: the name of a content
/// release, as the server gives it.
pub(super) fn is_content_hash(value: &str) -> bool {
    value.len() == 8 && value.bytes().all(is_lower_hex)
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// The platform keys of the published builds. A report names no other key: a
/// build for another system reports no platform, and the header of its sync
/// still names the key.
const PLATFORMS: [&str; 5] = [
    "darwin-arm64",
    "darwin-x86_64",
    "linux-arm64",
    "linux-x86_64",
    "windows-x86_64",
];

pub(super) fn is_platform(value: &str) -> bool {
    PLATFORMS.contains(&value)
}

/// True for a version that a report may carry: two to four groups of one to
/// five digits, joined by dots, such as `0.1.9`. After them it may hold `-`
/// or `+` and one to 16 letters, digits, dots, and hyphens, such as
/// `0.2.0-rc1`.
///
/// [`crate::version::validate`] takes any 64 letters and digits, which a
/// token would pass. This rule takes only what reads as a version.
pub(super) fn is_version(value: &str) -> bool {
    let (core, suffix) = match value.find(['-', '+']) {
        Some(at) => (&value[..at], Some(&value[at + 1..])),
        None => (value, None),
    };
    let groups: Vec<&str> = core.split('.').collect();
    (2..=4).contains(&groups.len())
        && groups.iter().all(|group| {
            (1..=5).contains(&group.len()) && group.bytes().all(|b| b.is_ascii_digit())
        })
        && suffix.is_none_or(|suffix| {
            (1..=16).contains(&suffix.len())
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
}

// ------------------------------------------------------------ the events ---

/// One line of the run log: one thing that one run did.
///
/// The same shape is on the disk and in the report. A field that an event
/// does not use is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// 16 hexadecimal characters, drawn at random. The server stores an event
    /// once, however often a report repeats it.
    pub id: String,
    /// When the line was written, by the clock of this machine.
    pub at_unix: u64,
    pub command: Command,
    pub code: Code,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    /// The HTTP status of the answer, when the cause was an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<Rule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// A content hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// A version of this program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Event {
    pub(super) fn new(command: Command, code: Code) -> Self {
        Self {
            id: new_id(),
            at_unix: now_unix(),
            command,
            code,
            cause: None,
            status: None,
            rule: None,
            count: None,
            hash: None,
            version: None,
        }
    }

    /// True when every value passes its rule. The server applies the same
    /// rules, and stores no event that breaks one.
    pub fn is_valid(&self) -> bool {
        is_event_id(&self.id)
            && is_time(self.at_unix)
            && self
                .status
                .is_none_or(|status| (100..=599).contains(&status))
            && self.count.is_none_or(|count| count <= MAX_COUNT)
            && self.hash.as_deref().is_none_or(is_content_hash)
            && self.version.as_deref().is_none_or(is_version)
    }

    /// Sets the hash, when it is one that a report may carry.
    pub(super) fn hash(&mut self, hash: &str) -> &mut Self {
        self.hash = Some(hash.to_string()).filter(|hash| is_content_hash(hash));
        self
    }

    /// Sets the version, when it is one that a report may carry.
    pub(super) fn version(&mut self, version: &str) -> &mut Self {
        self.version = Some(version.to_string()).filter(|version| is_version(version));
        self
    }

    pub(super) fn count(&mut self, count: usize) -> &mut Self {
        self.count = Some(bounded(count));
        self
    }

    pub(super) fn rule(&mut self, rule: Rule) -> &mut Self {
        self.rule = Some(rule);
        self
    }

    pub(super) fn failure(&mut self, failure: Failure) -> &mut Self {
        self.cause = Some(failure.cause);
        self.status = failure.status.filter(|status| (100..=599).contains(status));
        self
    }
}

/// An id for one event. With no random source, the time and the process make
/// the id.
fn new_id() -> String {
    use std::fmt::Write as _;

    let mut bytes = [0u8; 8];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        bytes = (nanos ^ (u64::from(std::process::id()) << 40)).to_be_bytes();
    }
    let mut id = String::with_capacity(16);
    for byte in bytes {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selfupdate;

    use super::super::MAX_TIME;

    #[test]
    fn the_rules_of_a_value_are_the_rules_of_the_server() {
        assert!(is_platform("darwin-arm64"));
        assert!(is_platform("linux-x86_64"));
        for bad in ["darwin", "Darwin-arm64", "freebsd-x86_64", "s3cr3t-9f2c"] {
            assert!(!is_platform(bad), "{bad}");
        }
        for good in ["0.1.9", "1.0", "10.20.30.40", "0.2.0-rc1", "1.0.0+build.5"] {
            assert!(is_version(good), "{good}");
        }
        for bad in [
            "",
            "1",
            "v0.1.9",
            "0.1.9 ",
            "0..9",
            "1.2.3.4.5",
            "123456.1",
            "0.1.9-",
            "0.1.9-rc1-with-a-long-tail",
            // What version::validate takes, and a report does not.
            "s3cr3t-9f2c",
            "abcdefghijklmnopqrstuvwxyz0123456789",
        ] {
            assert!(!is_version(bad), "{bad}");
        }
        // The version of this build is one that a report carries.
        assert!(is_version(selfupdate::CURRENT_VERSION));
        assert!(is_time(1_790_683_100));
        assert!(!is_time(0) && !is_time(MAX_TIME + 1));
        assert!(is_content_hash("a377aa94"));
        assert!(!is_content_hash("a377aa9") && !is_content_hash("a377aa9g"));
        assert_eq!(new_id().len(), 16);
        assert!(is_event_id(&new_id()));
        assert_ne!(new_id(), new_id());
    }
}
