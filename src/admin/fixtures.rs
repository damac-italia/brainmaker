// SPDX-License-Identifier: GPL-3.0-or-later

//! Holds the helpers that the tests of several admin modules use: fleet rows,
//! reports, run log lines, and removal views.

use serde_json::json;

use crate::selfupdate;
use crate::testutil::{Route, Server};

use super::diagnose::{LoggedEvent, Report};
use super::findings::findings;
use super::fleet::Client;
use super::removal_view::Removal;

pub(super) const OPERATOR_ONE: &str = "brainmaker-sync-operator-one";

pub(super) fn client(
    client_id: &str,
    operator: Option<&str>,
    retired: bool,
    last_seen_at: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "client_id": client_id,
        "operator": operator,
        "display_name": operator,
        "retired": retired,
        "first_seen_at": last_seen_at,
        "last_seen_at": last_seen_at,
        "last_ip": "203.0.113.7",
        "last_user_agent": "brainmaker/0.1.8",
        "platform": "darwin-arm64",
        "brainmaker_version": format!("v-{client_id}"),
        "content_version": "a377aa94",
        "outbox_pending": 1,
        "last_push_at": last_seen_at,
        "notes_pushed_total": 2,
        "notes_pushed_7d": 1
    })
}

pub(super) fn fleet_body(clients: &[serde_json::Value]) -> String {
    serde_json::json!({
            "generated_at": "2026-09-29T21:00:00+02:00",
            "bundle": { "version": "a377aa94", "published_at": "2026-09-29T18:00:00+02:00", "files": 641 },
            "clients": clients,
        })
        .to_string()
}

pub(super) fn fleet_server(body: String) -> Server {
    Server::start(vec![
        Route::token("outbox:read", r#"{"access_token":"r"}"#),
        Route::get("/admin/clients", body),
    ])
}

/// The report of a laptop that works, as the server answers it.
pub(super) fn healthy() -> serde_json::Value {
    json!({
        "received_at": "2026-10-05T10:00:04+02:00",
        "at": "2026-10-05T10:00:02+02:00",
        "version": selfupdate::CURRENT_VERSION,
        "platform": "darwin-arm64",
        "content": {
            "installed_hash": "a377aa94",
            "installed_at": "2026-10-01T09:00:00+02:00",
            "present": true
        },
        "link": { "hook": "present", "block": "present", "skills": 12, "agent": "present" },
        "outbox": {
            "waiting": 0, "rejected": 0, "sent": 3, "ignored": 0,
            "last_push_at": "2026-10-04T18:12:40+02:00", "last_push_notes": 1,
            "operator": true
        },
        "events_dropped": 0
    })
}

/// A report whose outbox holds these counts.
pub(super) fn with_notes(waiting: u64, rejected: u64, sent: u64) -> serde_json::Value {
    let mut report = healthy();
    report["outbox"]["waiting"] = json!(waiting);
    report["outbox"]["rejected"] = json!(rejected);
    report["outbox"]["sent"] = json!(sent);
    report
}

/// One line of a run log, as the server answers it.
pub(super) fn logged(id: i64, command: &str, code: &str) -> serde_json::Value {
    json!({
        "id": id, "at": "2026-10-05T10:00:02+02:00", "command": command, "code": code,
        "cause": null, "status": null, "rule": null, "count": null, "hash": null,
        "version": null
    })
}

pub(super) fn with(
    mut value: serde_json::Value,
    key: &str,
    field: serde_json::Value,
) -> serde_json::Value {
    value[key] = field;
    value
}

/// What the server holds about a removal: the order, and `report`.
pub(super) fn removal_of_operator_one(
    outbox: &str,
    served_at: Option<&str>,
    report: Option<&serde_json::Value>,
) -> serde_json::Value {
    json!({
        "ordered_at": "2026-10-06T12:00:00+02:00",
        "ordered_by": "brainmaker-admin-one",
        "outbox": outbox,
        "served_at": served_at,
        "report": report,
    })
}

/// The removal finding for a retired client of operator-one that named
/// `version` at its last sync.
pub(super) fn removal_found(
    version: &str,
    removal: serde_json::Value,
    events: Vec<serde_json::Value>,
) -> String {
    let mut row = client(
        OPERATOR_ONE,
        Some("operator-one"),
        true,
        Some("2026-10-06T12:05:00+02:00"),
    );
    row["brainmaker_version"] = json!(version);
    let client: Client = serde_json::from_value(row).unwrap();
    let removal: Removal = serde_json::from_value(removal).unwrap();
    let events: Vec<LoggedEvent> = events
        .into_iter()
        .map(|event| serde_json::from_value(event).unwrap())
        .collect();
    // The last report of the machine says that its hook is gone. Under a
    // removal order that names no cause, so the removal is the one
    // finding after the retirement.
    let mut report = healthy();
    report["link"]["hook"] = json!("absent");
    let report: Report = serde_json::from_value(report).unwrap();
    let found = findings(
        &client,
        Some(&removal),
        Some(&report),
        &events,
        "2026-10-06T12:10:00+02:00",
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("retired"), "{found:?}");
    found[1].clone()
}
