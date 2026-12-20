// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads what the server holds about the removal of one client: the order
//! that the admin stored, and what the client said that it did.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::cause;
use crate::config::Config;
use crate::remote;
use crate::removal;

use super::rules::{check_client_id, check_time};
use super::{MAX_REPORT_BYTES, with_scope_hint};

/// Body of `GET {base}/admin/clients/<client_id>/removal`. Any other shape
/// fails the command, as for the fleet view.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalView {
    client_id: String,
    removal: Option<Removal>,
}

/// What the server holds about the removal of one client: the order that the
/// admin stored, and what the client said that it did.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Removal {
    /// When the server stored the order.
    pub ordered_at: String,
    /// The admin's client that stored it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ordered_by: Option<String>,
    /// What the order says about the outbox on that machine.
    pub outbox: removal::Outbox,
    /// When the server first gave the order to the client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_at: Option<String>,
    /// The removal report of the client. Nothing verified it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<RemovalReport>,
}

/// What a client said about its own removal. A value is absent when the
/// report held none, or when it broke its rule on the server.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RemovalReport {
    /// When the server received the report.
    pub received_at: String,
    pub outcome: removal::Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<removal::Root>,
    /// Notes on that machine that were never sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_unsent: Option<u64>,
}

/// Reads what the server holds about the removal of one client.
///
/// A server older than the removal order has no such route, and answers 404.
/// That reads as no order, so `diagnose` works against it as before.
pub(super) fn removal_of(config: &Config, client_id: &str) -> Result<Option<Removal>> {
    let url = config.admin_removal_url(client_id);
    let body = match remote::fetch_admin(config, &url, MAX_REPORT_BYTES) {
        Ok(body) => body,
        Err(error) if cause::of(&error).status == Some(404) => return Ok(None),
        Err(error) => return Err(with_scope_hint(error)),
    };
    checked_removal(&body, &url, client_id)
}

/// Parses the removal of `client_id` from the body that `url` answered, and
/// checks the client and each time.
pub(super) fn checked_removal(body: &str, url: &str, client_id: &str) -> Result<Option<Removal>> {
    let view: RemovalView = serde_json::from_str(body)
        .with_context(|| format!("{url} did not return the expected removal"))?;
    if view.client_id != client_id {
        bail!("the server answered with the removal of another client than {client_id}");
    }
    if let Some(removal) = &view.removal {
        check_time(&removal.ordered_at, "removal.ordered_at")?;
        if let Some(by) = &removal.ordered_by {
            check_client_id(by)?;
        }
        if let Some(time) = &removal.served_at {
            check_time(time, "removal.served_at")?;
        }
        if let Some(report) = &removal.report {
            check_time(&report.received_at, "removal.report.received_at")?;
        }
    }
    Ok(view.removal)
}
