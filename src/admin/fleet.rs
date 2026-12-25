// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the fleet view from the server, and picks the clients that an
//! operator or a selector names.

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::remote;

use super::rules::{check_client_id, check_operator, check_time};
use super::{AdminError, MAX_REPORT_BYTES};

/// Body of `GET {base}/admin/clients`. Any other shape fails the command, so
/// a change on the server cannot pass unseen.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fleet {
    pub generated_at: String,
    pub bundle: Bundle,
    pub clients: Vec<Client>,
}

/// The content every client should hold.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<u64>,
}

/// One client, as the server shows it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    #[serde(rename = "client_id")]
    pub id: String,
    pub operator: Option<String>,
    /// Part of the shape. The admin's brief carries no display name.
    #[serde(rename = "display_name")]
    _display_name: Option<String>,
    pub retired: bool,
    pub first_seen_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_ip: Option<String>,
    /// Part of the shape. `admin syncs` shows the user agent of each sync.
    #[serde(rename = "last_user_agent")]
    _last_user_agent: Option<String>,
    pub platform: Option<String>,
    pub brainmaker_version: Option<String>,
    pub content_version: Option<String>,
    pub outbox_pending: Option<u64>,
    pub last_push_at: Option<String>,
    pub notes_pushed_total: u64,
    pub notes_pushed_7d: u64,
}

/// Reads the fleet view, and checks every value that names a client, an
/// operator, or a time.
pub fn fleet(config: &Config) -> Result<Fleet, AdminError> {
    let url = config.admin_clients_url();
    let body = remote::fetch_admin(config, &url, MAX_REPORT_BYTES)?;
    let fleet: Fleet = remote::parsed(&body, &url, "the expected fleet view")?;
    check_fleet(&fleet)?;
    Ok(fleet)
}

fn check_fleet(fleet: &Fleet) -> Result<(), AdminError> {
    check_time(&fleet.generated_at, "generated_at")?;
    if let Some(time) = &fleet.bundle.published_at {
        check_time(time, "bundle.published_at")?;
    }
    for client in &fleet.clients {
        check_client_id(&client.id)?;
        if let Some(operator) = &client.operator {
            check_operator(operator)?;
        }
        for (what, time) in [
            ("first_seen_at", &client.first_seen_at),
            ("last_seen_at", &client.last_seen_at),
            ("last_push_at", &client.last_push_at),
        ] {
            if let Some(time) = time {
                check_time(time, what)?;
            }
        }
    }
    Ok(())
}

/// Which syncs to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    /// Every client of this operator, retired ones included.
    Operator(String),
    /// This one client.
    Client(String),
}

/// The fleet view's clock, and the clients that `selector` names.
pub(super) struct Selection {
    pub generated_at: String,
    pub clients: Vec<Client>,
}

/// The clients that `selector` names, from the fleet view, with the time of
/// that view. It fails when the fleet holds none.
pub(super) fn selected(config: &Config, selector: &Selector) -> Result<Selection, AdminError> {
    match selector {
        Selector::Client(client_id) => check_client_id(client_id)?,
        Selector::Operator(operator) => check_operator(operator)?,
    }
    let Fleet {
        generated_at,
        clients: all,
        ..
    } = fleet(config)?;
    let clients: Vec<Client> = all
        .into_iter()
        .filter(|client| match selector {
            Selector::Client(client_id) => &client.id == client_id,
            Selector::Operator(operator) => client.operator.as_deref() == Some(operator.as_str()),
        })
        .collect();
    if clients.is_empty() {
        return Err(match selector {
            Selector::Client(client_id) => AdminError::UnknownClient {
                client_id: client_id.clone(),
            },
            Selector::Operator(operator) => AdminError::NoClientOf {
                operator: operator.clone(),
            },
        });
    }
    Ok(Selection {
        generated_at,
        clients,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::fixtures::{client, fleet_body, fleet_server};
    use crate::config::Config;
    use crate::testutil::temp_dir;
    use std::fs;

    #[test]
    fn a_fleet_of_another_shape_is_refused() {
        let mut extra: serde_json::Value = serde_json::from_str(&fleet_body(&[])).unwrap();
        extra["access_enabled"] = serde_json::json!(true);
        let bad_time = fleet_body(&[client(
            "brainmaker-sync-g",
            Some("g"),
            false,
            Some("yesterday"),
        )]);
        let bad_id = fleet_body(&[client("Bad Client", Some("g"), false, None)]);
        for body in [extra.to_string(), bad_time, bad_id] {
            let server = fleet_server(body);
            let dir = temp_dir("admin-shape");
            let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
            assert!(fleet(&config).is_err());
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}
