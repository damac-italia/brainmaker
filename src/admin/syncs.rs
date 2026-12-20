// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the sync log of one client or of an operator's clients, and prints
//! each sync as one line.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::remote;

use super::fleet::{Selector, fleet};
use super::rules::{check_client_id, check_operator, check_time, instant};
use super::{MAX_REPORT_BYTES, with_scope_hint};

/// Body of `GET {base}/admin/clients/<client_id>/syncs`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncPage {
    syncs: Vec<SyncRow>,
}

/// One `GET /content/latest` of one client.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRow {
    pub id: i64,
    pub at: String,
    pub status: u16,
    pub ip: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brainmaker_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbox_pending: Option<u64>,
}

/// One sync, with the client that made it.
#[derive(Debug, Clone, Serialize)]
pub struct ClientSync {
    pub client_id: String,
    #[serde(flatten)]
    pub row: SyncRow,
}

/// Reads the newest `limit` syncs of the selected clients, newest first.
pub fn syncs(config: &Config, selector: &Selector, limit: u32) -> Result<Vec<ClientSync>> {
    let client_ids = match selector {
        Selector::Client(client_id) => {
            check_client_id(client_id)?;
            vec![client_id.clone()]
        }
        Selector::Operator(operator) => {
            check_operator(operator)?;
            let ids: Vec<String> = fleet(config)?
                .clients
                .into_iter()
                .filter(|client| client.operator.as_deref() == Some(operator.as_str()))
                .map(|client| client.id)
                .collect();
            if ids.is_empty() {
                bail!("the server registers no client to {operator}");
            }
            ids
        }
    };

    let mut rows = Vec::new();
    for client_id in client_ids {
        let url = config.admin_syncs_url(&client_id, limit);
        let body = remote::fetch_admin(config, &url, MAX_REPORT_BYTES).map_err(with_scope_hint)?;
        let page: SyncPage = serde_json::from_str(&body)
            .with_context(|| format!("{url} did not return the expected sync log"))?;
        for row in page.syncs {
            check_time(&row.at, "at")?;
            rows.push(ClientSync {
                client_id: client_id.clone(),
                row,
            });
        }
    }
    rows.sort_by(|a, b| {
        (instant(&b.row.at), &b.client_id, b.row.id).cmp(&(
            instant(&a.row.at),
            &a.client_id,
            a.row.id,
        ))
    });
    rows.truncate(limit as usize);
    Ok(rows)
}

/// One line for one sync: the time, the client, the status, the address, the
/// platform, the version, and the installed content.
pub fn sync_line(sync: &ClientSync) -> String {
    let value = |text: &Option<String>| {
        text.as_deref()
            .map_or_else(|| "-".to_string(), remote::printable)
    };
    format!(
        "{}  {}  {}  {}  {}  {}  {}",
        sync.row.at,
        sync.client_id,
        sync.row.status,
        remote::printable(&sync.row.ip),
        value(&sync.row.platform),
        value(&sync.row.brainmaker_version),
        value(&sync.row.content_version)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::fixtures::{client, fleet_body, fleet_server};
    use crate::config::Config;
    use crate::testutil::{Route, Server, temp_dir};
    use std::fs;

    fn row(id: i64, at: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "at": at, "status": 200, "ip": "203.0.113.7",
            "user_agent": "brainmaker/0.1.8", "platform": "darwin-arm64",
            "brainmaker_version": "0.1.8", "content_version": null, "outbox_pending": 0
        })
    }

    #[test]
    fn syncs_merge_the_clients_of_an_operator_newest_first() {
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[
                    client("brainmaker-sync-a", Some("gabriele"), false, None),
                    client("brainmaker-sync-b", Some("gabriele"), true, None),
                    client("brainmaker-sync-c", Some("anna"), false, None),
                ]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-a/syncs?limit=3",
                serde_json::json!({ "syncs": [
                    row(9, "2026-10-25T02:10:00+01:00"),
                    row(4, "2026-09-29T08:00:00+02:00"),
                ] })
                .to_string(),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-b/syncs?limit=3",
                serde_json::json!({ "syncs": [
                    row(8, "2026-10-25T02:30:00+02:00"),
                    row(1, "2026-01-15T13:00:00+01:00"),
                ] })
                .to_string(),
            ),
        ]);
        let dir = temp_dir("admin-syncs");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let rows = syncs(&config, &Selector::Operator("gabriele".into()), 3).unwrap();

        let order: Vec<(&str, i64)> = rows
            .iter()
            .map(|sync| (sync.client_id.as_str(), sync.row.id))
            .collect();
        assert_eq!(
            order,
            [
                ("brainmaker-sync-a", 9),
                ("brainmaker-sync-b", 8),
                ("brainmaker-sync-a", 4)
            ]
        );
        assert_eq!(
            sync_line(&rows[0]),
            "2026-10-25T02:10:00+01:00  brainmaker-sync-a  200  203.0.113.7  darwin-arm64  0.1.8  -"
        );
        let json = serde_json::to_value(&rows[0]).unwrap();
        assert_eq!(json["client_id"], "brainmaker-sync-a");
        assert_eq!(json["at"], "2026-10-25T02:10:00+01:00");
        assert!(json.get("content_version").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn syncs_of_one_client_skip_the_fleet() {
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients/brainmaker-sync-old/syncs?limit=50",
                serde_json::json!({ "syncs": [row(1, "2026-09-20T09:00:00+02:00")] }).to_string(),
            ),
        ]);
        let dir = temp_dir("admin-syncs-client");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let rows = syncs(&config, &Selector::Client("brainmaker-sync-old".into()), 50).unwrap();

        assert_eq!(rows.len(), 1);
        assert!(!server.received().iter().any(|r| r.path == "/admin/clients"));
        assert!(syncs(&config, &Selector::Client("../admin".into()), 50).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn syncs_of_an_operator_with_no_client_fail() {
        let server = fleet_server(fleet_body(&[]));
        let dir = temp_dir("admin-syncs-none");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let error = syncs(&config, &Selector::Operator("nobody".into()), 50).unwrap_err();

        assert!(
            format!("{error:#}").contains("no client to nobody"),
            "{error:#}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
