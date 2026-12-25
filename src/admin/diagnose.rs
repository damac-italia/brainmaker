// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the diagnostics of each selected client from the server, checks the
//! values that are not words of a fixed list, and names the findings.

use serde::{Deserialize, Serialize};

use crate::cause::Cause;
use crate::config::{Config, validate_hash};
use crate::diagnostics::{Agent, Code, Command};
use crate::link::Presence;
use crate::outbox::Rule;
use crate::remote::{self, RemoteError};
use crate::version;

use super::findings::findings;
use super::fleet::{Selector, selected};
use super::removal_view::{Removal, removal_of};
use super::rules::check_time;
use super::{AdminError, MAX_REPORT_BYTES};

/// How many lines of the run log `diagnose` asks the server for, so that
/// findings read more history than `--limit` prints. This is the largest
/// page that `--limit` could ask for before.
const FINDING_LINES: u32 = 1000;

/// Body of `GET {base}/admin/clients/<client_id>/diagnostics`. Any other
/// shape fails the command, as for the fleet view.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagnostics {
    client_id: String,
    report: Option<Report>,
    events: Vec<LoggedEvent>,
}

/// The last report of one client, as the server stored it. The client wrote
/// every value but `received_at`, and nothing verified them. A value is
/// absent when the report held none, or when it broke its rule on the server.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// When the server received the report.
    pub received_at: String,
    /// The clock of the client when it read its state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub content: ReportedContent,
    pub link: ReportedLink,
    pub outbox: ReportedOutbox,
    /// Lines of that report that the server did not know, and dropped.
    pub events_dropped: u64,
}

/// The content that a client says it holds.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub present: Option<bool>,
}

/// What a client says `link` wrote on its machine.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedLink {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook: Option<Presence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<Presence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<Agent>,
}

/// The notes that a client says it holds.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedOutbox {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<u64>,
    /// Entries in the outbox that push does not read as a note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_push_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_push_notes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<bool>,
}

/// One line of the run log of a client, as the server stored it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoggedEvent {
    pub id: i64,
    /// The clock of the client when it wrote the line.
    pub at: String,
    pub command: Command,
    pub code: Code,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<Rule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// What the admin reads of one client: what the server saw, what the client
/// reported, why no note arrives, and the newest lines of the run log.
#[derive(Debug, Serialize)]
pub struct Diagnosis {
    pub client_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    pub retired: bool,
    /// The removal order of this client and what came of it, when the server
    /// holds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removal: Option<Removal>,
    /// The last sync that the server saw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    /// The version that the client named at that sync.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brainmaker_version: Option<String>,
    /// The notes of this client that the server holds.
    pub notes_stored: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    /// Each cause that the server and the report show for a client that
    /// sends no note, or that is not current.
    pub findings: Vec<String>,
    /// The run log, newest first.
    pub events: Vec<LoggedEvent>,
}

/// Reads, for each selected client, the report and up to `FINDING_LINES`
/// lines of the run log, names what they show, and keeps the newest `limit`
/// lines for output.
///
/// The fleet view gives the clients of an operator, and what the server saw
/// of each one. The client sent the rest itself: this command asks no client
/// for anything.
pub fn diagnose(
    config: &Config,
    selector: &Selector,
    limit: u32,
) -> Result<Vec<Diagnosis>, AdminError> {
    let selection = selected(config, selector)?;
    let generated_at = selection.generated_at;
    selection
        .clients
        .into_iter()
        .map(|client| {
            let url = config.admin_diagnostics_url(&client.id, FINDING_LINES);
            let body =
                remote::fetch_admin(config, &url, MAX_REPORT_BYTES).map_err(with_route_hint)?;
            let mut found: Diagnostics = remote::parsed(&body, &url, "the expected diagnostics")?;
            check_diagnostics(&found, &client.id)?;
            // Only a retired client can have a removal order, so the others
            // cost no request.
            let removal = if client.retired {
                removal_of(config, &client.id)?
            } else {
                None
            };
            let findings = findings(
                &client,
                removal.as_ref(),
                found.report.as_ref(),
                &found.events,
                &generated_at,
            );
            found
                .events
                .truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            Ok(Diagnosis {
                findings,
                client_id: client.id,
                operator: client.operator,
                retired: client.retired,
                removal,
                last_sync_at: client.last_seen_at,
                brainmaker_version: client.brainmaker_version,
                notes_stored: client.notes_pushed_total,
                report: found.report,
                events: found.events,
            })
        })
        .collect()
}

/// Says that a server older than the diagnostics route answers 404 too.
fn with_route_hint(error: RemoteError) -> AdminError {
    if error.status() == Some(404) {
        return AdminError::NoDiagnostics(error);
    }
    error.into()
}

/// Checks every value of the diagnostics that is not a word of a fixed list:
/// the client, each time, each version, and each content hash.
fn check_diagnostics(found: &Diagnostics, client_id: &str) -> Result<(), AdminError> {
    if found.client_id != client_id {
        return Err(AdminError::OtherClient {
            what: "diagnostics",
            client_id: client_id.to_string(),
        });
    }
    let check_version = |value: &str| -> Result<(), AdminError> {
        if !version::validate(value) {
            return Err(AdminError::Version {
                value: value.to_string(),
            });
        }
        Ok(())
    };
    if let Some(report) = &found.report {
        check_time(&report.received_at, "received_at")?;
        for (what, time) in [
            ("at", &report.at),
            ("content.installed_at", &report.content.installed_at),
            ("outbox.last_push_at", &report.outbox.last_push_at),
        ] {
            if let Some(time) = time {
                check_time(time, what)?;
            }
        }
        if let Some(value) = &report.version {
            check_version(value)?;
        }
        if let Some(platform) = &report.platform
            && !platform
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        {
            return Err(AdminError::Platform {
                value: platform.clone(),
            });
        }
        if let Some(hash) = &report.content.installed_hash {
            validate_hash(hash)?;
        }
    }
    for event in &found.events {
        check_time(&event.at, "at")?;
        if let Some(value) = &event.version {
            check_version(value)?;
        }
        if let Some(hash) = &event.hash {
            validate_hash(hash)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::diagnosis_lines::diagnosis_lines;
    use super::*;
    use crate::admin::fixtures::{
        client, fleet_body, fleet_server, healthy, logged, removal_of_operator_one, with,
        with_notes,
    };
    use crate::selfupdate;
    use crate::testutil::{Route, Server, temp_dir};
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn diagnose_reads_the_removal_of_a_retired_client() {
        let removal = removal_of_operator_one(
            "keep",
            Some("2026-10-06T12:05:00+02:00"),
            Some(&json!({
                "received_at": "2026-10-06T12:05:01+02:00",
                "outcome": "removed",
                "root": "kept",
                "notes_unsent": 2,
            })),
        );
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[
                    client(
                        "brainmaker-sync-a",
                        Some("operator-one"),
                        false,
                        Some("2026-10-05T10:00:03+02:00"),
                    ),
                    client(
                        "brainmaker-sync-b",
                        Some("operator-one"),
                        true,
                        Some("2026-10-06T12:05:00+02:00"),
                    ),
                ]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-a/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-a", None, &[]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-b/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-b", None, &[]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-b/removal",
                json!({ "client_id": "brainmaker-sync-b", "removal": removal }).to_string(),
            ),
        ]);
        let dir = temp_dir("admin-diagnose-removal");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let diagnoses = diagnose(&config, &Selector::Operator("operator-one".into()), 5).unwrap();

        // The client that is not retired costs no request for a removal.
        let asked: Vec<String> = server.received().into_iter().map(|r| r.path).collect();
        assert_eq!(
            asked
                .iter()
                .filter(|path| path.ends_with("/removal"))
                .count(),
            1,
            "{asked:?}"
        );
        assert!(diagnoses[0].removal.is_none());
        let lines = diagnosis_lines(&diagnoses[1]);
        assert_eq!(lines[0], "operator-one  brainmaker-sync-b  retired");
        assert_eq!(
            lines[2],
            "  removal   ordered 2026-10-06T12:00:00+02:00  outbox keep  served \
             2026-10-06T12:05:00+02:00  reported removed 2026-10-06T12:05:01+02:00  root kept  \
             notes unsent 2"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("removed itself from that machine")),
            "{lines:?}"
        );
        let json = serde_json::to_value(&diagnoses).unwrap();
        assert!(json[0].get("removal").is_none());
        assert_eq!(json[1]["removal"]["report"]["outcome"], "removed");

        // A removal of another shape, or of another client, is refused.
        for body in [
            json!({ "client_id": "brainmaker-sync-x", "removal": null }).to_string(),
            json!({ "client_id": "brainmaker-sync-b", "removal": null, "wipe": true }).to_string(),
            json!({ "client_id": "brainmaker-sync-b", "removal": { "ordered_at": "soon", "outbox": "keep" } }).to_string(),
        ] {
            let server = Server::start(vec![
                Route::token("outbox:read", r#"{"access_token":"r"}"#),
                Route::get("/admin/clients/brainmaker-sync-b/removal", body.clone()),
            ]);
            let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
            assert!(removal_of(&config, "brainmaker-sync-b").is_err(), "{body}");
        }

        // A server with no such route holds no order, as far as this command
        // can tell.
        let old = Server::start(vec![Route::token("outbox:read", r#"{"access_token":"r"}"#)]);
        let config = Config::for_test_with_credentials(&dir, &old.base(), &old.base());
        assert!(removal_of(&config, "brainmaker-sync-b").unwrap().is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    fn diagnostics_body(
        client_id: &str,
        report: Option<&serde_json::Value>,
        events: &[serde_json::Value],
    ) -> String {
        json!({ "client_id": client_id, "report": report, "events": events }).to_string()
    }

    /// The server of the diagnose test: two clients of one operator and one
    /// client of another.
    fn diagnose_operator_server() -> Server {
        let mut absent = with_notes(0, 0, 0);
        absent["link"] =
            json!({ "hook": "absent", "block": "absent", "skills": 0, "agent": "present" });
        let events = vec![
            with(
                logged(8, "sync", "content.up_to_date"),
                "hash",
                json!("a377aa94"),
            ),
            with(
                with(
                    logged(7, "sync", "content.unreachable"),
                    "cause",
                    json!("http"),
                ),
                "status",
                json!(503),
            ),
            with(
                logged(6, "self-update", "update.installed"),
                "version",
                json!("0.1.9"),
            ),
            with(
                with(logged(5, "push", "push.rejected"), "rule", json!("kind")),
                "count",
                json!(2),
            ),
        ];
        let mut first = client(
            "brainmaker-sync-a",
            Some("operator-one"),
            false,
            Some("2026-10-05T10:00:03+02:00"),
        );
        first["brainmaker_version"] = json!(selfupdate::CURRENT_VERSION);
        first["notes_pushed_total"] = json!(0);
        let mut second = client(
            "brainmaker-sync-b",
            Some("operator-one"),
            true,
            Some("2026-09-01T10:00:03+02:00"),
        );
        second["brainmaker_version"] = json!("0.1.7");
        Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[
                    first,
                    second,
                    client("brainmaker-sync-c", Some("operator-two"), false, None),
                ]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-a/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-a", Some(&absent), &events),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-b/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-b", None, &[]),
            ),
        ])
    }

    /// A temporary directory and configuration for the diagnose server.
    fn diagnose_operator_fixture() -> (Server, PathBuf, Config) {
        let server = diagnose_operator_server();
        let dir = temp_dir("admin-diagnose");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        (server, dir, config)
    }

    #[test]
    fn diagnose_reads_every_client_of_an_operator_and_prints_what_it_found() {
        let (server, dir, config) = diagnose_operator_fixture();

        let diagnoses = diagnose(&config, &Selector::Operator("operator-one".into()), 20).unwrap();

        assert_eq!(diagnoses.len(), 2);
        let received = server.received();
        assert_eq!(received[0].form("scope").as_deref(), Some("outbox:read"));
        assert!(
            received[1..]
                .iter()
                .all(|request| request.header("authorization") == Some("Bearer read-token"))
        );
        let version = selfupdate::CURRENT_VERSION;
        assert_eq!(
            diagnosis_lines(&diagnoses[0]),
            [
                "operator-one  brainmaker-sync-a".to_string(),
                format!(
                    "  server    last sync 2026-10-05T10:00:03+02:00  version {version}  notes \
                     stored 0"
                ),
                "  report    received 2026-10-05T10:00:04+02:00  read on the client at \
                 2026-10-05T10:00:02+02:00"
                    .to_string(),
                format!("  software  {version}  darwin-arm64"),
                "  content   a377aa94  installed 2026-10-01T09:00:00+02:00  present".to_string(),
                "  link      hook absent  block absent  skills 0  agent present".to_string(),
                "  outbox    waiting 0  rejected 0  sent 0  ignored 0  last push \
                 2026-10-04T18:12:40+02:00  operator named"
                    .to_string(),
                "  finding   The SessionStart hook of brainmaker is not in the Claude settings \
                 of that machine. No Claude Code session there reads the briefing or learns of \
                 the outbox, so Claude writes no note. Run link on that machine. The admin's \
                 own install has no hook on purpose. Cowork does not run the SessionStart hook. \
                 For an operator who works in Cowork, check that the project links the folder \
                 ~/.brainmaker, that the instructions of the project tell Claude to read the \
                 briefing and to write the note in the outbox, and that the operator starts the \
                 work in that project."
                    .to_string(),
                "  log       2026-10-05T10:00:02+02:00  sync  content.up_to_date  a377aa94"
                    .to_string(),
                "  log       2026-10-05T10:00:02+02:00  sync  content.unreachable  http  HTTP 503"
                    .to_string(),
                "  log       2026-10-05T10:00:02+02:00  self-update  update.installed  0.1.9"
                    .to_string(),
                "  log       2026-10-05T10:00:02+02:00  push  push.rejected  rule kind  count 2"
                    .to_string(),
            ]
        );
        let lines = diagnosis_lines(&diagnoses[1]);
        assert_eq!(lines[0], "operator-one  brainmaker-sync-b  retired");
        assert_eq!(
            lines[1],
            "  server    last sync 2026-09-01T10:00:03+02:00  version 0.1.7  notes stored 2"
        );
        assert_eq!(lines[2], "  report    none");
        assert!(
            lines[3].starts_with("  finding   The registry marks"),
            "{lines:?}"
        );
        assert!(lines[4].contains("has no push"), "{lines:?}");
        assert_eq!(lines.len(), 5);

        // The JSON form: a key without a value is left out.
        let json = serde_json::to_value(&diagnoses).unwrap();
        assert_eq!(json[0]["client_id"], "brainmaker-sync-a");
        assert_eq!(json[0]["report"]["link"]["hook"], "absent");
        assert_eq!(json[0]["findings"].as_array().unwrap().len(), 1);
        assert_eq!(json[0]["events"][1]["status"], 503);
        assert!(json[0]["events"][0].get("cause").is_none());
        assert!(json[1].get("report").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn diagnose_of_one_client_reads_that_client_alone() {
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[
                    client("brainmaker-sync-a", Some("operator-one"), false, None),
                    client("brainmaker-sync-old", None, false, None),
                ]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-old/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-old", Some(&healthy()), &[]),
            ),
        ]);
        let dir = temp_dir("admin-diagnose-client");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let diagnoses =
            diagnose(&config, &Selector::Client("brainmaker-sync-old".into()), 5).unwrap();

        assert_eq!(diagnoses.len(), 1);
        assert_eq!(
            diagnosis_lines(&diagnoses[0])[0],
            "unregistered  brainmaker-sync-old"
        );
        let asked: Vec<String> = server.received().into_iter().map(|r| r.path).collect();
        assert_eq!(
            asked,
            [
                "/oauth2/token",
                "/admin/clients",
                "/admin/clients/brainmaker-sync-old/diagnostics?limit=1000"
            ]
        );
        // A client that the fleet does not list, and an ID that is none.
        let error =
            diagnose(&config, &Selector::Client("brainmaker-sync-x".into()), 5).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("knows no client with the ID brainmaker-sync-x"),
            "{error}"
        );
        assert!(diagnose(&config, &Selector::Client("../admin".into()), 5).is_err());
        let error = diagnose(&config, &Selector::Operator("nobody".into()), 5).unwrap_err();
        assert!(error.to_string().contains("no client to nobody"), "{error}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_server_without_the_diagnostics_route_gets_a_clear_error() {
        // The test server answers 404 for a route that it does not have, as a
        // server older than this route does.
        let server = fleet_server(fleet_body(&[client(
            "brainmaker-sync-a",
            Some("operator-one"),
            false,
            None,
        )]));
        let dir = temp_dir("admin-diagnose-old-server");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let error = diagnose(&config, &Selector::Operator("operator-one".into()), 20).unwrap_err();

        let text = crate::cause::chain(&error);
        assert!(text.contains("older than the diagnostics route"), "{text}");
        assert!(text.contains("HTTP 404"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn diagnostics_of_another_shape_are_refused() {
        let mut extra = healthy();
        extra["error_text"] = json!("cannot read the URL");
        let mut bad_time = healthy();
        bad_time["received_at"] = json!("yesterday");
        let mut bad_hash = healthy();
        bad_hash["content"]["installed_hash"] = json!("../../etc");
        let mut bad_version = healthy();
        bad_version["version"] = json!("0.1.9\u{1b}[2J");
        let mut bad_word = healthy();
        bad_word["link"]["hook"] = json!("maybe");
        let mut bad_platform = healthy();
        bad_platform["platform"] = json!("darwin arm64\u{7}");
        let a = "brainmaker-sync-a";
        for body in [
            diagnostics_body(a, Some(&extra), &[]),
            diagnostics_body(a, Some(&bad_time), &[]),
            diagnostics_body(a, Some(&bad_hash), &[]),
            diagnostics_body(a, Some(&bad_version), &[]),
            diagnostics_body(a, Some(&bad_word), &[]),
            diagnostics_body(a, Some(&bad_platform), &[]),
            // A line with a word that this program does not know.
            diagnostics_body(a, None, &[logged(1, "sync", "content.replaced")]),
            diagnostics_body(a, None, &[logged(1, "rm -rf", "content.updated")]),
            diagnostics_body(
                a,
                None,
                &[with(
                    logged(1, "sync", "content.updated"),
                    "at",
                    json!("now"),
                )],
            ),
            diagnostics_body(
                a,
                None,
                &[with(
                    logged(1, "sync", "content.updated"),
                    "text",
                    json!("x"),
                )],
            ),
            // The diagnostics of another client than the one that was asked.
            diagnostics_body("brainmaker-sync-b", None, &[]),
        ] {
            let server = Server::start(vec![
                Route::token("outbox:read", r#"{"access_token":"r"}"#),
                Route::get(
                    "/admin/clients",
                    fleet_body(&[client(a, Some("operator-one"), false, None)]),
                ),
                Route::get(
                    "/admin/clients/brainmaker-sync-a/diagnostics?limit=1000",
                    body.clone(),
                ),
            ]);
            let dir = temp_dir("admin-diagnose-shape");
            let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
            assert!(
                diagnose(&config, &Selector::Client(a.into()), 20).is_err(),
                "accepted {body}"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_findings_read_more_lines_than_the_command_prints() {
        let mut events: Vec<serde_json::Value> = (2..=30)
            .rev()
            .map(|id| logged(id, "sync", "content.up_to_date"))
            .collect();
        events.push(with(
            with(logged(1, "sync", "push.rejected"), "rule", json!("kind")),
            "count",
            json!(1),
        ));
        let mut row = client(
            "brainmaker-sync-a",
            Some("operator-one"),
            false,
            Some("2026-10-05T10:00:03+02:00"),
        );
        row["brainmaker_version"] = json!(selfupdate::CURRENT_VERSION);
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get("/admin/clients", fleet_body(&[row])),
            Route::get(
                "/admin/clients/brainmaker-sync-a/diagnostics?limit=1000",
                diagnostics_body("brainmaker-sync-a", Some(&with_notes(0, 1, 0)), &events),
            ),
        ]);
        let dir = temp_dir("admin-diagnose-findings-lines");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let diagnoses =
            diagnose(&config, &Selector::Client("brainmaker-sync-a".into()), 5).unwrap();

        assert_eq!(diagnoses.len(), 1);
        assert_eq!(diagnoses[0].events.len(), 5);
        assert!(
            diagnoses[0]
                .findings
                .iter()
                .any(|finding| finding.contains("kind")),
            "{:?}",
            diagnoses[0].findings
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
