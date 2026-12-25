// SPDX-License-Identifier: GPL-3.0-or-later

//! The state of this machine, read from its files alone, and the places
//! outside the root where `link` writes. A removal order reads the same places.

use std::path::PathBuf;

use serde::Serialize;

use crate::config::Config;
use crate::link::{self, Presence};
use crate::outbox;
use crate::schedule::Agents;
use crate::selfupdate;

use super::event::{Agent, is_content_hash, is_platform, is_version};
use super::{MAX_COUNT, bounded, is_time, now_unix};

/// The state of this machine, read from its files alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct State {
    /// When the state was read, by the clock of this machine.
    pub at_unix: Option<u64>,
    pub software: Software,
    pub content: Content,
    pub link: Link,
    pub outbox: Outbox,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Software {
    pub version: Option<String>,
    /// The platform key, when it is the key of a published build.
    pub platform: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Content {
    /// The hash in `state.json`.
    pub installed_hash: Option<String>,
    pub installed_at_unix: Option<u64>,
    /// True when `content/` is a directory.
    pub present: bool,
}

/// What `link` wrote outside the root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    /// The `SessionStart` hook in the Claude settings.
    pub hook: Presence,
    /// The block in `CLAUDE.md`.
    pub block: Presence,
    /// The skill links into the content directory.
    pub skills: u64,
    pub agent: Agent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outbox {
    pub waiting: u64,
    pub rejected: u64,
    pub sent: u64,
    /// Entries in the outbox that push does not read as a note: a file with
    /// a name that does not end in `.md`, or a directory.
    pub ignored: u64,
    /// The end of the last push that sent a note, from `push.json`.
    pub last_push_at_unix: Option<u64>,
    pub last_push_notes: Option<u64>,
    /// True when the `operator` file holds a name.
    pub operator: bool,
}

/// Where the state looks for what `link` wrote outside the root. A removal
/// order removes what `link` wrote from the same places.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// The Claude configuration directory, when the home directory is known.
    pub claude: Option<PathBuf>,
    /// The location of the hourly agent, on a system that has one.
    pub agents: Option<Agents>,
}

#[cfg(not(test))]
pub fn places() -> Places {
    Places {
        claude: link::claude_dir().ok(),
        agents: Agents::resolve(None, false).ok().flatten(),
    }
}

#[cfg(test)]
thread_local! {
    /// The places of a test. With none set, the state reads no directory
    /// outside the root, so no test reads the real home directory.
    static TEST_PLACES: std::cell::RefCell<Places> = std::cell::RefCell::new(Places::default());
}

#[cfg(test)]
pub fn places() -> Places {
    TEST_PLACES.with(|places| places.borrow().clone())
}

/// Makes the state of this thread read `claude` as the Claude configuration
/// directory, and `agents` as the location of the hourly agent. A removal
/// order that this thread obeys acts on the same two places.
#[cfg(test)]
pub fn look_in_this_test(claude: &std::path::Path, agents: Option<Agents>) {
    TEST_PLACES.with(|places| {
        *places.borrow_mut() = Places {
            claude: Some(claude.to_path_buf()),
            agents,
        };
    });
}

/// Reads the state. It makes no request and changes no file.
pub fn state(config: &Config) -> State {
    let places = places();
    let installed = crate::state::read(&config.state_file());
    let bridge = places
        .claude
        .as_deref()
        .map(|claude| link::bridge(&config.content_dir(), claude));
    let agent = match &places.agents {
        Some(agents) if agents.plist().is_file() => Agent::Present,
        Some(_) => Agent::Absent,
        None => Agent::None,
    };
    let counts = outbox::counts(config);
    let pushed = outbox::read_push_state(config);
    State {
        at_unix: Some(now_unix()).filter(|at| is_time(*at)),
        software: Software {
            version: Some(selfupdate::CURRENT_VERSION.to_string())
                .filter(|version| is_version(version)),
            platform: Some(selfupdate::platform_key()).filter(|key| is_platform(key)),
        },
        content: Content {
            installed_hash: installed
                .as_ref()
                .map(|held| held.hash.clone())
                .filter(|hash| is_content_hash(hash)),
            installed_at_unix: installed
                .map(|held| held.updated_at_unix)
                .filter(|at| is_time(*at)),
            present: config.content_dir().is_dir(),
        },
        link: Link {
            hook: bridge.map_or(Presence::Unknown, |bridge| bridge.hook),
            block: bridge.map_or(Presence::Unknown, |bridge| bridge.block),
            skills: bridge.map_or(0, |bridge| bounded(bridge.skills)),
            agent,
        },
        outbox: Outbox {
            waiting: bounded(counts.waiting),
            rejected: bounded(counts.rejected),
            sent: bounded(outbox::sent_count(
                config,
                usize::try_from(MAX_COUNT).unwrap_or(usize::MAX),
            )),
            ignored: bounded(outbox::ignored_count(
                config,
                usize::try_from(MAX_COUNT).unwrap_or(usize::MAX),
            )),
            last_push_at_unix: pushed
                .map(|push| push.last_push_at_unix)
                .filter(|at| is_time(*at)),
            last_push_notes: pushed.map(|push| push.last_push_notes.min(MAX_COUNT)),
            operator: outbox::read_operator(config).is_some(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;
    use std::path::Path;

    use crate::diagnostics::fixtures::settled_note;
    use crate::testutil::temp_dir;

    const NOTE: &str = "---\nkind: fact\ndomain: damac\n---\n\n# Lezione\n";

    // ------------------------------------------------------- the state ---

    /// Writes the files that `state` reads, and points this thread at their
    /// Claude directory.
    fn populate_the_state_files(config: &Config, dir: &Path) -> Agents {
        crate::state::write(&config.state_file(), &crate::state::State::new("a377aa94")).unwrap();
        fs::create_dir_all(config.content_dir()).unwrap();
        settled_note(config, "2026-09-30-a.md", NOTE);
        for (folder, name) in [
            (config.rejected_dir(), "2026-09-29-b.md"),
            (config.rejected_dir(), "2026-09-29-c.md"),
            (config.sent_dir().join("2026-09"), "2026-09-28-d.md"),
            (config.sent_dir().join("2026-09"), "2026-09-28-e.md"),
            (config.sent_dir().join("2026-08"), "2026-08-28-f.md"),
        ] {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(name), NOTE).unwrap();
        }
        fs::write(
            config.rejected_dir().join("2026-09-29-b.md.reason.txt"),
            "why\n",
        )
        .unwrap();
        fs::write(
            config.push_state_file(),
            r#"{"last_push_at_unix":1790500000,"last_push_notes":2}"#,
        )
        .unwrap();
        fs::write(config.operator_file(), "operator-one\n").unwrap();
        // A note with the wrong ending, and a note in a folder: push reads
        // neither, and the state counts both.
        fs::write(config.outbox_dir().join("2026-09-30-g.txt"), NOTE).unwrap();
        let folder = config.outbox_dir().join("2026-09");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("2026-09-30-h.md"), NOTE).unwrap();
        let claude = dir.join("claude");
        fs::create_dir_all(&claude).unwrap();
        fs::write(
            claude.join("settings.json"),
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"x sync # brainmaker-link"}]}]}}"#,
        )
        .unwrap();
        let agents = Agents::unloaded(&dir.join("agents"));
        look_in_this_test(&claude, Some(agents.clone()));
        agents
    }

    #[test]
    fn the_state_is_read_from_the_files_of_this_machine() {
        let dir = temp_dir("diagnostics-state");
        let config = Config::for_test(&dir.join("root"), "http://127.0.0.1:9");
        fs::create_dir_all(config.root()).unwrap();

        // Nothing is installed, and no place outside the root is known.
        let empty = state(&config);
        assert_eq!(
            empty.software.version.as_deref(),
            Some(selfupdate::CURRENT_VERSION)
        );
        assert_eq!(
            empty.content,
            Content {
                installed_hash: None,
                installed_at_unix: None,
                present: false
            }
        );
        assert_eq!(empty.link.hook, Presence::Unknown);
        assert_eq!(empty.link.agent, Agent::None);
        assert_eq!(
            empty.outbox,
            Outbox {
                waiting: 0,
                rejected: 0,
                sent: 0,
                ignored: 0,
                last_push_at_unix: None,
                last_push_notes: None,
                operator: false
            }
        );

        let agents = populate_the_state_files(&config, &dir);

        let read = state(&config);

        assert_eq!(read.content.installed_hash.as_deref(), Some("a377aa94"));
        assert!(read.content.installed_at_unix.is_some());
        assert!(read.content.present);
        assert_eq!(
            read.link,
            Link {
                hook: Presence::Present,
                block: Presence::Absent,
                skills: 0,
                agent: Agent::Absent
            }
        );
        assert_eq!(
            read.outbox,
            Outbox {
                waiting: 1,
                rejected: 2,
                sent: 3,
                ignored: 2,
                last_push_at_unix: Some(1_790_500_000),
                last_push_notes: Some(2),
                operator: true
            }
        );
        fs::create_dir_all(dir.join("agents")).unwrap();
        fs::write(agents.plist(), "<plist/>").unwrap();
        assert_eq!(state(&config).link.agent, Agent::Present);

        // The state as a report carries it: a value that is absent is null.
        let json = serde_json::to_value(&empty).unwrap();
        assert_eq!(json["content"]["installed_hash"], serde_json::Value::Null);
        assert_eq!(json["link"]["hook"], "unknown");
        assert_eq!(json["link"]["agent"], "none");
        assert_eq!(json["outbox"]["operator"], false);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_hash_that_is_not_a_release_name_is_not_in_the_state() {
        let dir = temp_dir("diagnostics-hash");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        // The client takes 8 letters and digits, and the server names a
        // release with 8 hexadecimal characters.
        crate::state::write(&config.state_file(), &crate::state::State::new("ZZZZZZZZ")).unwrap();
        assert_eq!(state(&config).content.installed_hash, None);
        fs::remove_dir_all(&dir).unwrap();
    }
}
