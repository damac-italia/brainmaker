// SPDX-License-Identifier: GPL-3.0-or-later

//! The document that `status --json` prints.
//!
//! The document is a public contract, which `docs/man/brainmaker.md` owns.
//! Within one `schema` number, no field and no word is renamed or removed. A
//! value that does not exist is `null`, never a text such as `<none>`.
//!
//! A document travels further than a terminal, so it leaves out the lengths of
//! the credentials and the name of the operator. An address and the text of an
//! error, which names the address, enter it only with `--endpoints`.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::{ContentState, Snapshot};
use crate::config;
use crate::remote::Latest;
use crate::secretstore;
use crate::selfupdate::Check;

/// The number of the contract.
const SCHEMA: u32 = 1;

#[derive(Serialize)]
pub(super) struct Document<'a> {
    schema: u32,
    generated_at_unix: u64,
    root: String,
    content_dir: String,
    store_path: String,
    settings: Settings,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_base: Option<&'a str>,
    /// `None` leaves the field out, and `Value::Null` says that no credential
    /// is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    token_url: Option<Value>,
    auth: Auth,
    key_class: &'static str,
    binding: Binding,
    signing: Signing,
    content: Content<'a>,
    software: Software<'a>,
    outbox: Outbox,
}

#[derive(Serialize)]
struct Settings {
    source: SettingsSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    imported_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    import_file_removed: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SettingsSource {
    Imported,
    SealedStore,
    Environment,
}

#[derive(Serialize)]
struct Auth {
    kind: AuthKind,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum AuthKind {
    Absent,
    ClientCredentials,
}

#[derive(Serialize)]
struct Binding {
    kind: BindingKind,
    weak: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum BindingKind {
    MachineIdentifier,
    HomeDirectoryPath,
    None,
}

#[derive(Serialize)]
struct Signing {
    #[serde(rename = "software_keys")]
    software: usize,
    #[serde(rename = "content_keys")]
    content: usize,
    #[serde(rename = "removal_keys")]
    removal: usize,
}

#[derive(Serialize)]
struct Content<'a> {
    installed_hash: Option<&'a str>,
    installed_at_unix: Option<u64>,
    sequence: Option<u64>,
    present: bool,
    latest_hash: Option<&'a str>,
    latest_sequence: Option<u64>,
    state: ContentState,
    /// `None` leaves the field out, and `Value::Null` says that the check
    /// worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    state_reason: Option<Value>,
}

#[derive(Serialize)]
struct Software<'a> {
    version: &'static str,
    platform: &'a str,
    published_version: Option<&'a str>,
    update: SoftwareUpdate,
    /// As `state_reason` of the content.
    #[serde(skip_serializing_if = "Option::is_none")]
    update_reason: Option<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SoftwareUpdate {
    None,
    Available,
    NotBuiltForPlatform,
    CannotCheck,
}

#[derive(Serialize)]
struct Outbox {
    /// Whether the machine knows its operator. The name stays out.
    operator_named: bool,
    waiting: usize,
    rejected: usize,
    last_push_at_unix: Option<u64>,
    last_report_at_unix: Option<u64>,
}

impl<'a> Document<'a> {
    /// The document for `snapshot`. `endpoints` adds the two addresses and the
    /// two reasons of a failed check.
    pub(super) fn new(snapshot: &'a Snapshot, endpoints: bool) -> Self {
        let text = |path: &Path| path.display().to_string();
        Self {
            schema: SCHEMA,
            generated_at_unix: snapshot.now_unix,
            root: text(&snapshot.root),
            content_dir: text(&snapshot.content_dir),
            store_path: text(&snapshot.store_path),
            settings: Settings::new(&snapshot.source),
            api_base: endpoints.then_some(snapshot.api_base.as_str()),
            token_url: endpoints.then(|| snapshot.token_url.as_deref().into()),
            auth: Auth {
                kind: if snapshot.has_credentials {
                    AuthKind::ClientCredentials
                } else {
                    AuthKind::Absent
                },
            },
            key_class: snapshot.key_class,
            binding: Binding {
                kind: match snapshot.binding {
                    secretstore::Binding::Machine => BindingKind::MachineIdentifier,
                    secretstore::Binding::HomePath => BindingKind::HomeDirectoryPath,
                    secretstore::Binding::None => BindingKind::None,
                },
                weak: snapshot.binding.is_weak(),
            },
            signing: Signing {
                software: snapshot.software_keys,
                content: snapshot.content_keys,
                removal: snapshot.removal_keys,
            },
            content: Content::new(snapshot, endpoints),
            software: Software::new(snapshot, endpoints),
            outbox: Outbox {
                operator_named: snapshot.operator.is_some(),
                waiting: snapshot.notes_waiting,
                rejected: snapshot.notes_rejected,
                last_push_at_unix: snapshot.last_push_at_unix,
                last_report_at_unix: snapshot.last_report_at_unix,
            },
        }
    }
}

impl Settings {
    fn new(source: &config::Source) -> Self {
        let (source, imported_from, import_file_removed) = match source {
            config::Source::Imported { from, removed } => (
                SettingsSource::Imported,
                Some(from.display().to_string()),
                Some(*removed),
            ),
            config::Source::Stored => (SettingsSource::SealedStore, None, None),
            config::Source::Environment => (SettingsSource::Environment, None, None),
        };
        Self {
            source,
            imported_from,
            import_file_removed,
        }
    }
}

impl<'a> Content<'a> {
    fn new(snapshot: &'a Snapshot, endpoints: bool) -> Self {
        let installed = snapshot.installed.as_ref();
        let latest = match &snapshot.latest {
            Ok(Latest::Release(release)) => Some(release),
            Ok(Latest::Removal(_)) | Err(_) => None,
        };
        Self {
            installed_hash: installed.map(|state| state.hash.as_str()),
            installed_at_unix: installed.map(|state| state.updated_at_unix),
            sequence: installed.and_then(|state| state.sequence),
            present: snapshot.content_present,
            latest_hash: latest.map(|release| release.hash.as_str()),
            latest_sequence: latest.and_then(|release| release.sequence),
            state: snapshot.content_state(),
            state_reason: endpoints.then(|| reason(&snapshot.latest)),
        }
    }
}

impl<'a> Software<'a> {
    fn new(snapshot: &'a Snapshot, endpoints: bool) -> Self {
        let (published_version, update) = match &snapshot.software {
            Ok(Check::UpToDate { version, .. }) => (Some(version.as_str()), SoftwareUpdate::None),
            Ok(Check::Newer { latest, .. }) => (Some(latest.as_str()), SoftwareUpdate::Available),
            Ok(Check::NewerElsewhere { latest, .. }) => {
                (Some(latest.as_str()), SoftwareUpdate::NotBuiltForPlatform)
            }
            Err(_) => (None, SoftwareUpdate::CannotCheck),
        };
        Self {
            version: snapshot.software_version,
            platform: &snapshot.platform,
            published_version,
            update,
            update_reason: endpoints.then(|| reason(&snapshot.software)),
        }
    }
}

/// Why a check failed, or `null` when it worked.
fn reason<T>(answer: &Result<T, String>) -> Value {
    answer.as_ref().err().map(String::as_str).into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fixtures::{current, imported, release, removal_ordered, unreachable};
    use super::*;

    fn json_of(snapshot: &Snapshot, endpoints: bool) -> Value {
        serde_json::to_value(Document::new(snapshot, endpoints)).unwrap()
    }

    /// Every snapshot of the fixtures.
    fn every_case() -> [Snapshot; 4] {
        [current(), unreachable(), removal_ordered(), imported()]
    }

    #[test]
    fn the_json_matches_the_contract() {
        let document = json_of(&current(), false);
        assert_eq!(
            document,
            json!({
                "schema": 1,
                "generated_at_unix": 1_790_683_200,
                "root": "/Users/you/.brainmaker",
                "content_dir": "/Users/you/.brainmaker/content",
                "store_path": "/Users/you/.brainmaker/confidential/config.enc",
                "settings": {"source": "sealed_store"},
                "auth": {"kind": "client_credentials"},
                "key_class": "release",
                "binding": {"kind": "machine_identifier", "weak": false},
                "signing": {"software_keys": 1, "content_keys": 1, "removal_keys": 1},
                "content": {
                    "installed_hash": "a1b2c3d4",
                    "installed_at_unix": 1_790_500_000,
                    "sequence": 1_790_498_500,
                    "present": true,
                    "latest_hash": "a1b2c3d4",
                    "latest_sequence": 1_790_498_500,
                    "state": "up_to_date"
                },
                "software": {
                    "version": "0.1.6",
                    "platform": "darwin-arm64",
                    "published_version": "0.1.6",
                    "update": "none"
                },
                "outbox": {
                    "operator_named": true,
                    "waiting": 2,
                    "rejected": 1,
                    "last_push_at_unix": 1_790_510_400,
                    "last_report_at_unix": 1_790_681_400
                }
            })
        );
        assert!(!document.to_string().contains("api.example.test"));

        // A value that does not exist is null, and its field stays.
        let document = json_of(&unreachable(), false);
        assert_eq!(document["auth"], json!({"kind": "absent"}));
        assert_eq!(
            document["binding"],
            json!({"kind": "home_directory_path", "weak": true})
        );
        assert_eq!(
            document["content"],
            json!({
                "installed_hash": null,
                "installed_at_unix": null,
                "sequence": null,
                "present": false,
                "latest_hash": null,
                "latest_sequence": null,
                "state": "cannot_check"
            })
        );
        assert_eq!(
            document["software"],
            json!({
                "version": "0.1.6",
                "platform": "darwin-arm64",
                "published_version": null,
                "update": "cannot_check"
            })
        );
        assert_eq!(
            document["outbox"],
            json!({
                "operator_named": false,
                "waiting": 0,
                "rejected": 0,
                "last_push_at_unix": null,
                "last_report_at_unix": null
            })
        );

        let unbound = Snapshot {
            binding: secretstore::Binding::None,
            ..current()
        };
        assert_eq!(
            json_of(&unbound, false)["binding"],
            json!({"kind": "none", "weak": true})
        );

        // An import adds its two fields.
        let document = json_of(&imported(), false);
        assert_eq!(
            document["settings"],
            json!({
                "source": "imported",
                "imported_from": "/Users/you/brainmaker.env",
                "import_file_removed": true
            })
        );
        assert_eq!(document["software"]["update"], "available");
        let document = json_of(&removal_ordered(), false);
        assert_eq!(document["software"]["update"], "not_built_for_platform");
        assert_eq!(document["software"]["published_version"], "9.9.9");
    }

    #[test]
    fn the_json_holds_no_placeholder_text() {
        for snapshot in every_case() {
            for endpoints in [false, true] {
                let text = json_of(&snapshot, endpoints).to_string();
                assert!(!text.contains("<none>"), "{text}");
                assert!(!text.contains("<unknown>"), "{text}");
            }
        }
    }

    #[test]
    fn the_json_names_no_endpoint_unless_asked() {
        for snapshot in every_case() {
            let text = json_of(&snapshot, false).to_string();
            for part in ["api.example.test", "https:", "api_base", "url", "reason"] {
                assert!(!text.contains(part), "{part:?} is in {text}");
            }
        }

        let document = json_of(&unreachable(), true);
        let base = "https://api.example.test/v1/brainmaker";
        assert_eq!(document["api_base"], base);
        assert_eq!(document.get("token_url"), Some(&Value::Null));
        assert_eq!(
            document["content"]["state_reason"],
            format!("cannot read {base}/content/latest: the request timed out")
        );
        assert_eq!(
            document["software"]["update_reason"],
            format!("cannot read {base}/software/brainmaker: the request timed out")
        );

        // A check that worked has no reason, and its field stays.
        let document = json_of(&current(), true);
        assert_eq!(
            document["token_url"],
            "https://api.example.test/swetsi/v1/oauth2/token"
        );
        for (group, field) in [("content", "state_reason"), ("software", "update_reason")] {
            assert_eq!(document[group].get(field), Some(&Value::Null));
        }
    }

    #[test]
    fn each_state_has_its_word() {
        // The hash and the sequence of the installed release, whether
        // `content/` is there, and the offered release.
        let with = |present: bool, hash: &str, sequence: Option<u64>| Snapshot {
            content_present: present,
            latest: Ok(release(hash, sequence)),
            ..current()
        };
        let held = 1_790_498_500;
        let unordered = {
            let mut snapshot = with(true, "e5f6a7b8", None);
            snapshot.installed.as_mut().unwrap().sequence = None;
            snapshot
        };
        let nothing_installed = Snapshot {
            installed: None,
            ..current()
        };
        for (word, snapshot) in [
            ("up_to_date", current()),
            // The same hash is never `not_newer`, whatever its sequence.
            ("up_to_date", with(true, "a1b2c3d4", None)),
            ("stale", with(false, "a1b2c3d4", None)),
            ("stale", with(true, "e5f6a7b8", Some(held + 1))),
            ("stale", unordered),
            ("not_installed", nothing_installed),
            ("cannot_check", unreachable()),
            ("not_newer", with(true, "e5f6a7b8", Some(held))),
            ("not_newer", with(true, "e5f6a7b8", Some(held - 1))),
            ("not_newer", with(true, "e5f6a7b8", None)),
            ("removal_ordered", removal_ordered()),
        ] {
            let content = &json_of(&snapshot, false)["content"];
            assert_eq!(content["state"], word, "{content}");
        }

        let content = &json_of(&removal_ordered(), false)["content"];
        for field in ["latest_hash", "latest_sequence"] {
            assert_eq!(content.get(field), Some(&Value::Null), "{field}");
        }
    }

    #[test]
    fn the_json_names_no_operator() {
        let snapshot = current();
        let name = snapshot.operator.clone().unwrap();
        for endpoints in [false, true] {
            let document = json_of(&snapshot, endpoints);
            assert_eq!(document["outbox"]["operator_named"], true);
            assert!(!document.to_string().contains(&name), "{document}");
        }
    }
}
