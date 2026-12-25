// SPDX-License-Identifier: GPL-3.0-or-later

//! The fleet view in the shape of the admin's brief: the state of each team
//! and the lines that the status command prints.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::remote;

use super::fleet::{Bundle, Client, Fleet};
use super::rules::instant;

/// The fleet in the shape of the admin's brief: one entry per operator, and
/// the clients that no operator holds.
#[derive(Debug, Serialize)]
pub struct TeamState {
    pub generated_at: String,
    pub bundle: Bundle,
    pub operators: BTreeMap<String, OperatorState>,
    pub unregistered: Vec<Unregistered>,
}

/// One operator. A key without a value is left out.
#[derive(Debug, Serialize)]
pub struct OperatorState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brainmaker_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_push_at: Option<String>,
    pub notes_pushed_total: u64,
    pub notes_pushed_7d: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbox_pending: Option<u64>,
    pub clients: Vec<ClientState>,
}

/// One client of an operator.
#[derive(Debug, Serialize)]
pub struct ClientState {
    pub client_id: String,
    pub retired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brainmaker_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ip: Option<String>,
}

/// One client that no operator holds.
#[derive(Debug, Serialize)]
pub struct Unregistered {
    pub client_id: String,
    pub retired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ip: Option<String>,
}

/// Builds the admin's shape from the fleet view.
///
/// The client ID, the platform, the versions, the last sync, and the notes
/// waiting come from the operator's most recently seen client that is not
/// retired. The note counts and the last push cover all of the operator's
/// clients.
pub fn team_state(fleet: &Fleet) -> TeamState {
    let mut by_operator: BTreeMap<String, Vec<&Client>> = BTreeMap::new();
    let mut unregistered = Vec::new();
    for client in &fleet.clients {
        match &client.operator {
            Some(operator) => by_operator
                .entry(operator.clone())
                .or_default()
                .push(client),
            None => unregistered.push(Unregistered {
                client_id: client.id.clone(),
                retired: client.retired,
                last_sync_at: client.last_seen_at.clone(),
                last_ip: client.last_ip.clone(),
            }),
        }
    }

    let operators = by_operator
        .into_iter()
        .map(|(operator, clients)| {
            let current = clients
                .iter()
                .filter(|client| !client.retired)
                .max_by_key(|client| {
                    (
                        client.last_seen_at.as_deref().and_then(instant),
                        std::cmp::Reverse(client.id.clone()),
                    )
                });
            let last_push_at = clients
                .iter()
                .filter_map(|client| client.last_push_at.as_deref())
                .max_by_key(|time| instant(time))
                .map(str::to_string);
            let state = OperatorState {
                client_id: current.map(|client| client.id.clone()),
                platform: current.and_then(|client| client.platform.clone()),
                brainmaker_version: current.and_then(|client| client.brainmaker_version.clone()),
                content_version: current.and_then(|client| client.content_version.clone()),
                last_sync_at: current.and_then(|client| client.last_seen_at.clone()),
                last_push_at,
                notes_pushed_total: clients.iter().map(|client| client.notes_pushed_total).sum(),
                notes_pushed_7d: clients.iter().map(|client| client.notes_pushed_7d).sum(),
                outbox_pending: current.and_then(|client| client.outbox_pending),
                clients: clients
                    .iter()
                    .map(|client| ClientState {
                        client_id: client.id.clone(),
                        retired: client.retired,
                        platform: client.platform.clone(),
                        brainmaker_version: client.brainmaker_version.clone(),
                        content_version: client.content_version.clone(),
                        last_sync_at: client.last_seen_at.clone(),
                        last_ip: client.last_ip.clone(),
                    })
                    .collect(),
            };
            (operator, state)
        })
        .collect();

    TeamState {
        generated_at: fleet.generated_at.clone(),
        bundle: fleet.bundle.clone(),
        operators,
        unregistered,
    }
}

/// One line per operator, then one line per client that no operator holds.
/// Every value from the server loses its control characters.
pub fn status_lines(state: &TeamState) -> Vec<String> {
    let value = |text: &Option<String>| {
        text.as_deref()
            .map_or_else(|| "-".to_string(), remote::printable)
    };
    let mut lines = Vec::new();
    for (operator, entry) in &state.operators {
        if !entry.clients.is_empty() && entry.clients.iter().all(|client| client.retired) {
            lines.push(format!(
                "{operator}  retired  {} client(s)  sent in 7 days {}",
                entry.clients.len(),
                entry.notes_pushed_7d
            ));
            continue;
        }
        lines.push(format!(
            "{operator}  last sync {}  version {}  platform {}  waiting {}  sent in 7 days {}",
            value(&entry.last_sync_at),
            value(&entry.brainmaker_version),
            value(&entry.platform),
            entry
                .outbox_pending
                .map_or_else(|| "-".to_string(), |count| count.to_string()),
            entry.notes_pushed_7d
        ));
    }
    for client in &state.unregistered {
        let retired = if client.retired { "  retired" } else { "" };
        lines.push(format!(
            "unregistered  {}{retired}  last sync {}  ip {}",
            client.client_id,
            value(&client.last_sync_at),
            value(&client.last_ip)
        ));
    }
    if lines.is_empty() {
        lines.push("The server knows no client.".to_string());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::fleet::fleet;
    use super::*;
    use crate::admin::fixtures::{client, fleet_body, fleet_server};
    use crate::config::Config;
    use crate::testutil::temp_dir;
    use std::fs;

    #[test]
    fn the_team_state_takes_the_newest_live_client_and_sums_the_notes() {
        let server = fleet_server(fleet_body(&[
            client(
                "brainmaker-sync-operator-one",
                Some("operator-one"),
                false,
                Some("2026-10-25T02:30:00+02:00"),
            ),
            // Seen later by the instant, though its text sorts first.
            client(
                "brainmaker-sync-operator-one-2",
                Some("operator-one"),
                false,
                Some("2026-10-25T02:10:00+01:00"),
            ),
            // Seen last of all, but retired.
            client(
                "brainmaker-sync-operator-one-old",
                Some("operator-one"),
                true,
                Some("2026-10-26T09:00:00+01:00"),
            ),
            client(
                "brainmaker-sync-old",
                None,
                false,
                Some("2026-09-20T09:00:00+02:00"),
            ),
        ]));
        let dir = temp_dir("admin-team");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let state = team_state(&fleet(&config).unwrap());
        let json = serde_json::to_value(&state).unwrap();

        let operator_one = &json["operators"]["operator-one"];
        assert_eq!(operator_one["client_id"], "brainmaker-sync-operator-one-2");
        assert_eq!(
            operator_one["brainmaker_version"],
            "v-brainmaker-sync-operator-one-2"
        );
        assert_eq!(operator_one["last_sync_at"], "2026-10-25T02:10:00+01:00");
        assert_eq!(
            operator_one["last_push_at"], "2026-10-26T09:00:00+01:00",
            "all clients"
        );
        assert_eq!(operator_one["notes_pushed_total"], 6);
        assert_eq!(operator_one["notes_pushed_7d"], 3);
        assert_eq!(operator_one["outbox_pending"], 1);
        assert_eq!(operator_one["clients"].as_array().unwrap().len(), 3);
        assert_eq!(operator_one["clients"][2]["retired"], true);
        assert!(operator_one.get("access_enabled").is_none());
        assert_eq!(
            json["unregistered"],
            serde_json::json!([{
                "client_id": "brainmaker-sync-old",
                "retired": false,
                "last_sync_at": "2026-09-20T09:00:00+02:00",
                "last_ip": "203.0.113.7"
            }])
        );
        assert_eq!(json["bundle"]["files"], 641);
        assert_eq!(json["generated_at"], "2026-09-29T21:00:00+02:00");

        let lines = status_lines(&state);
        assert_eq!(
            lines[0],
            "operator-one  last sync 2026-10-25T02:10:00+01:00  version v-brainmaker-sync-operator-one-2  \
             platform darwin-arm64  waiting 1  sent in 7 days 3"
        );
        assert_eq!(
            lines[1],
            "unregistered  brainmaker-sync-old  last sync 2026-09-20T09:00:00+02:00  ip 203.0.113.7"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_without_a_value_is_left_out() {
        let mut never = client(
            "brainmaker-sync-operator-two",
            Some("operator-two"),
            false,
            None,
        );
        for key in [
            "platform",
            "brainmaker_version",
            "content_version",
            "outbox_pending",
            "last_ip",
        ] {
            never[key] = serde_json::Value::Null;
        }
        let mut body: serde_json::Value = serde_json::from_str(&fleet_body(&[never])).unwrap();
        body["bundle"] =
            serde_json::json!({ "version": null, "published_at": null, "files": null });
        let server = fleet_server(body.to_string());
        let dir = temp_dir("admin-left-out");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let json = serde_json::to_value(team_state(&fleet(&config).unwrap())).unwrap();

        assert_eq!(json["bundle"], serde_json::json!({}));
        let operator_two = json["operators"]["operator-two"].as_object().unwrap();
        let keys: Vec<&str> = operator_two.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "client_id",
                "notes_pushed_total",
                "notes_pushed_7d",
                "clients"
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_operator_whose_clients_are_all_retired_says_so() {
        let mut first = client(
            "brainmaker-sync-a",
            Some("operator-one"),
            true,
            Some("2026-10-05T10:00:03+02:00"),
        );
        first["notes_pushed_7d"] = serde_json::json!(1);
        let mut second = client(
            "brainmaker-sync-b",
            Some("operator-one"),
            true,
            Some("2026-10-04T10:00:03+02:00"),
        );
        second["notes_pushed_7d"] = serde_json::json!(2);
        let server = fleet_server(fleet_body(&[first, second]));
        let dir = temp_dir("admin-status-retired-operator");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let state = team_state(&fleet(&config).unwrap());
        let lines = status_lines(&state);

        assert_eq!(
            lines,
            ["operator-one  retired  2 client(s)  sent in 7 days 3"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_retired_client_that_no_operator_holds_says_so() {
        let server = fleet_server(fleet_body(&[client(
            "brainmaker-sync-old",
            None,
            true,
            Some("2026-09-20T09:00:00+02:00"),
        )]));
        let dir = temp_dir("admin-status-retired-unregistered");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let state = team_state(&fleet(&config).unwrap());
        let json = serde_json::to_value(&state).unwrap();

        assert_eq!(
            json["unregistered"],
            serde_json::json!([{
                "client_id": "brainmaker-sync-old",
                "retired": true,
                "last_sync_at": "2026-09-20T09:00:00+02:00",
                "last_ip": "203.0.113.7"
            }])
        );
        let lines = status_lines(&state);
        assert_eq!(
            lines,
            ["unregistered  brainmaker-sync-old  retired  last sync \
              2026-09-20T09:00:00+02:00  ip 203.0.113.7"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
