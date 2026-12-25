// SPDX-License-Identifier: GPL-3.0-or-later

//! The snapshots that the tests of `status` print.

use std::path::PathBuf;

use super::Snapshot;
use crate::config::Source;
use crate::remote::{ContentRelease, Latest};
use crate::removal::{Order, Outbox};
use crate::secretstore::Binding;
use crate::selfupdate::{Build, Check};
use crate::state::State;

/// A release of the server.
pub(super) fn release(hash: &str, sequence: Option<u64>) -> Latest {
    Latest::Release(ContentRelease {
        hash: hash.to_string(),
        sha256: "0".repeat(64),
        size_bytes: 7,
        sequence,
    })
}

/// A machine that is current: the example of the manual.
pub(super) fn current() -> Snapshot {
    Snapshot {
        now_unix: 1_790_683_200,
        root: PathBuf::from("/Users/you/.brainmaker"),
        content_dir: PathBuf::from("/Users/you/.brainmaker/content"),
        store_path: PathBuf::from("/Users/you/.brainmaker/confidential/config.enc"),
        source: Source::Stored,
        api_base: "https://api.example.test/v1/brainmaker".to_string(),
        token_url: Some("https://api.example.test/swetsi/v1/oauth2/token".to_string()),
        has_credentials: true,
        credentials_summary: "client-credentials grant, client id 13 characters, secret 17 \
                              characters"
            .to_string(),
        key_class: "release",
        binding: Binding::Machine,
        software_keys: 1,
        content_keys: 1,
        removal_keys: 1,
        installed: Some(State {
            hash: "a1b2c3d4".to_string(),
            updated_at_unix: 1_790_500_000,
            sequence: Some(1_790_498_500),
        }),
        content_present: true,
        latest: Ok(release("a1b2c3d4", Some(1_790_498_500))),
        software_version: "0.1.6",
        platform: "darwin-arm64".to_string(),
        software: Ok(Check::UpToDate {
            version: "0.1.6".to_string(),
            platform: "darwin-arm64".to_string(),
            build: None,
        }),
        update_command: "/Users/you/brainmaker self-update".to_string(),
        operator: Some("an-operator".to_string()),
        notes_waiting: 2,
        notes_rejected: 1,
        last_push_at_unix: Some(1_790_510_400),
        last_report_at_unix: Some(1_790_681_400),
    }
}

/// A machine with nothing installed and no credential, which cannot reach the
/// server. The two reasons name the address, as the ones of `remote` do.
pub(super) fn unreachable() -> Snapshot {
    let reason = |route: &str| {
        format!("cannot read https://api.example.test/v1/brainmaker/{route}: the request timed out")
    };
    Snapshot {
        token_url: None,
        has_credentials: false,
        credentials_summary: "absent".to_string(),
        binding: Binding::HomePath,
        installed: None,
        content_present: false,
        latest: Err(reason("content/latest")),
        software: Err(reason("software/brainmaker")),
        operator: None,
        notes_waiting: 0,
        notes_rejected: 0,
        last_push_at_unix: None,
        last_report_at_unix: None,
        ..current()
    }
}

/// A machine whose removal the administrator ordered, on a platform that the
/// newer version has no build for.
pub(super) fn removal_ordered() -> Snapshot {
    Snapshot {
        latest: Ok(Latest::Removal(Order {
            outbox: Outbox::Keep,
            issued_at: 1_790_600_000,
        })),
        software: Ok(Check::NewerElsewhere {
            latest: "9.9.9".to_string(),
            platform: "darwin-arm64".to_string(),
            offered: vec!["linux-amd64".to_string(), "windows-amd64".to_string()],
        }),
        ..current()
    }
}

/// A first run that imported its settings, with newer content and a newer
/// build on the server.
pub(super) fn imported() -> Snapshot {
    Snapshot {
        source: Source::Imported {
            from: PathBuf::from("/Users/you/brainmaker.env"),
            removed: true,
        },
        latest: Ok(release("e5f6a7b8", Some(1_790_600_000))),
        software: Ok(Check::Newer {
            latest: "9.9.9".to_string(),
            platform: "darwin-arm64".to_string(),
            build: Build {
                sha256: "0".repeat(64),
            },
        }),
        ..current()
    }
}
