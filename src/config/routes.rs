// SPDX-License-Identifier: GPL-3.0-or-later

//! The routes of the two APIs, and the checks that a configured route passes.

use thiserror::Error;

use crate::provision;

use super::API_BASE_ENV;

/// Default route of the token endpoint, under the `OAuth2` endpoint.
pub(super) const DEFAULT_TOKEN_PATH: &str = "oauth2/token";

/// Default route that returns the latest content hash.
pub(super) const DEFAULT_CONTENT_LATEST_PATH: &str = "content/latest";

/// Default route that returns one content archive.
pub(super) const DEFAULT_CONTENT_ARCHIVE_PATH: &str = "content/{hash}.zip";

/// Default route that returns the signed software manifest.
pub(super) const DEFAULT_SOFTWARE_MANIFEST_PATH: &str = "software/brainmaker";

/// Default route that returns one replacement binary.
pub(super) const DEFAULT_SOFTWARE_BINARY_PATH: &str =
    "software/brainmaker-{version}-{platform}{ext}";

/// Default route that receives one note. The note name follows it.
pub(super) const DEFAULT_OUTBOX_PATH: &str = "outbox";

/// Default route that names the operator of this client.
pub(super) const DEFAULT_WHOAMI_PATH: &str = "whoami";

/// Default route that receives the diagnostic report of this client.
pub(super) const DEFAULT_DIAGNOSTICS_PATH: &str = "diagnostics";

/// Default route of the notes that wait for the admin.
pub(super) const DEFAULT_ADMIN_OUTBOX_PATH: &str = "admin/outbox";

/// Default route of the fleet view.
pub(super) const DEFAULT_ADMIN_CLIENTS_PATH: &str = "admin/clients";

/// A route that must not go into a URL. No variant holds the value, because it
/// can come from the provisioning file.
#[derive(Debug, Error)]
pub enum RouteError {
    #[error("{key} is empty")]
    Empty { key: &'static str },
    #[error(
        "{key} must be a route under the base URL, not a whole URL. \
         Put the scheme and the host in {API_BASE_ENV}."
    )]
    WholeUrl { key: &'static str },
    #[error("{key} holds a \"..\" segment, which would leave the base URL")]
    Parent { key: &'static str },
    #[error("{key} holds a space or a character we cannot put in a URL")]
    Unsendable { key: &'static str },
}

/// The ten routes this client asks for, each relative to a base URL.
///
/// No route name is required in the provisioning file. An absent key takes the
/// generic default above, so a deployment that does not want its route names in
/// a public repository sets all ten and the repository learns nothing.
#[derive(Debug, Clone)]
pub struct Routes {
    pub(super) token: String,
    pub(super) content_latest: String,
    pub(super) content_archive: String,
    pub(super) software_manifest: String,
    pub(super) software_binary: String,
    pub(super) outbox: String,
    pub(super) whoami: String,
    pub(super) diagnostics: String,
    pub(super) admin_outbox: String,
    pub(super) admin_clients: String,
}

impl Default for Routes {
    fn default() -> Self {
        Self {
            token: DEFAULT_TOKEN_PATH.to_string(),
            content_latest: DEFAULT_CONTENT_LATEST_PATH.to_string(),
            content_archive: DEFAULT_CONTENT_ARCHIVE_PATH.to_string(),
            software_manifest: DEFAULT_SOFTWARE_MANIFEST_PATH.to_string(),
            software_binary: DEFAULT_SOFTWARE_BINARY_PATH.to_string(),
            outbox: DEFAULT_OUTBOX_PATH.to_string(),
            whoami: DEFAULT_WHOAMI_PATH.to_string(),
            diagnostics: DEFAULT_DIAGNOSTICS_PATH.to_string(),
            admin_outbox: DEFAULT_ADMIN_OUTBOX_PATH.to_string(),
            admin_clients: DEFAULT_ADMIN_CLIENTS_PATH.to_string(),
        }
    }
}

impl Routes {
    /// Reads the ten routes from one source, and checks each one.
    ///
    /// `value` returns the configured route for a key, or `None` for the
    /// default.
    pub fn load(value: impl Fn(&str) -> Option<String>) -> Result<Self, RouteError> {
        let mut routes = Routes::default();
        for key in provision::ROUTE_KEYS {
            let Some(raw) = value(key) else { continue };
            let checked = check_route(key, &raw)?;
            match key {
                provision::KEY_TOKEN_PATH => routes.token = checked,
                provision::KEY_CONTENT_LATEST_PATH => routes.content_latest = checked,
                provision::KEY_CONTENT_ARCHIVE_PATH => routes.content_archive = checked,
                provision::KEY_SOFTWARE_MANIFEST_PATH => routes.software_manifest = checked,
                provision::KEY_SOFTWARE_BINARY_PATH => routes.software_binary = checked,
                provision::KEY_OUTBOX_PATH => routes.outbox = checked,
                provision::KEY_WHOAMI_PATH => routes.whoami = checked,
                provision::KEY_DIAGNOSTICS_PATH => routes.diagnostics = checked,
                provision::KEY_ADMIN_OUTBOX_PATH => routes.admin_outbox = checked,
                provision::KEY_ADMIN_CLIENTS_PATH => routes.admin_clients = checked,
                _ => {}
            }
        }
        Ok(routes)
    }
}

/// Fails for a route we must not put in a URL, and returns the usable form.
///
/// A route joins a base URL that the TLS rule already accepted. It must
/// therefore stay under that base: an absolute URL would move the request to
/// another host, and a `..` segment would climb out of the base path.
fn check_route(key: &'static str, value: &str) -> Result<String, RouteError> {
    let route = value.trim().trim_start_matches('/');

    if route.is_empty() {
        return Err(RouteError::Empty { key });
    }
    if value.contains("://") {
        return Err(RouteError::WholeUrl { key });
    }
    if route.split('/').any(|segment| segment == "..") {
        return Err(RouteError::Parent { key });
    }
    if !route.chars().all(|c| matches!(c, '!'..='~')) {
        return Err(RouteError::Unsendable { key });
    }

    Ok(route.to_string())
}

/// Joins a base URL and a route.
pub(super) fn join(base: &str, route: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_route_that_leaves_the_base_url() {
        // A whole URL would move the request to another host.
        assert!(check_route("KEY", "https://evil.example/x").is_err());
        // A parent segment would climb out of the base path.
        assert!(check_route("KEY", "content/../../admin").is_err());
        assert!(check_route("KEY", "../admin").is_err());
        // A space cannot go into a URL.
        assert!(check_route("KEY", "content/two words").is_err());
        assert!(check_route("KEY", "").is_err());
        assert!(check_route("KEY", "   ").is_err());
    }

    #[test]
    fn an_error_for_a_route_names_the_key_and_holds_no_part_of_the_value() {
        for value in ["https://kX7v/Qp2m", "kX7v/../Qp2m", "kX7v Qp2m"] {
            let error = check_route("KEY", value).unwrap_err();
            for shown in [error.to_string(), format!("{error:?}")] {
                assert!(shown.contains("KEY"), "got {shown}");
                assert!(
                    !shown.contains("kX7v") && !shown.contains("Qp2m"),
                    "got {shown}"
                );
            }
        }
    }

    #[test]
    fn accepts_a_route_and_strips_its_leading_slash() {
        assert_eq!(
            check_route("KEY", "/content/latest").unwrap(),
            "content/latest"
        );
        assert_eq!(
            check_route("KEY", " content/latest ").unwrap(),
            "content/latest"
        );
        // A segment that merely contains two dots is not a parent segment.
        assert_eq!(
            check_route("KEY", "content/v1..2/x").unwrap(),
            "content/v1..2/x"
        );
    }
}
