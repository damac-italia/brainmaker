// SPDX-License-Identifier: GPL-3.0-or-later

//! The URL of each request. Every one is a route under a base URL.

use super::Config;
use super::routes::join;

impl Config {
    /// URL that returns the latest content hash as JSON.
    pub fn latest_url(&self) -> String {
        join(&self.base_url, &self.routes.content_latest)
    }

    /// URL of the archive for one hash. Validate the hash first.
    pub fn archive_url(&self, hash: &str) -> String {
        join(
            &self.base_url,
            &self.routes.content_archive.replace("{hash}", hash),
        )
    }

    /// URL that returns the software manifest as JSON.
    pub fn software_url(&self) -> String {
        join(&self.base_url, &self.routes.software_manifest)
    }

    /// URL of the replacement binary for one version and platform.
    ///
    /// The URL is derived from the base URL, so it cannot leave the host that
    /// the provisioning file names. The manifest therefore carries no URL, and
    /// nothing that a release publishes discloses the API host.
    pub fn binary_url(&self, version: &str, platform: &str) -> String {
        let route = self
            .routes
            .software_binary
            .replace("{version}", version)
            .replace("{platform}", platform)
            .replace("{ext}", std::env::consts::EXE_SUFFIX);
        join(&self.base_url, &route)
    }

    /// URL that receives the note `name`. Check the name first: it becomes a
    /// path segment.
    pub fn outbox_url(&self, name: &str) -> String {
        join(&self.base_url, &format!("{}/{name}", self.routes.outbox))
    }

    /// URL that names the operator of this client.
    pub fn whoami_url(&self) -> String {
        join(&self.base_url, &self.routes.whoami)
    }

    /// URL that receives the diagnostic report of this client.
    pub fn diagnostics_url(&self) -> String {
        join(&self.base_url, &self.routes.diagnostics)
    }

    /// URL that receives the removal report of this client: `/removal` under
    /// the diagnostics route. It is the last report of a machine, so it takes
    /// no route key of its own.
    pub fn removal_report_url(&self) -> String {
        join(
            &self.base_url,
            &format!("{}/removal", self.routes.diagnostics),
        )
    }

    /// URL of the removal of one client: `admin retire` puts a signed order
    /// there, and `admin diagnose` reads what came of it. Check the client ID
    /// first: it becomes a path segment.
    pub fn admin_removal_url(&self, client_id: &str) -> String {
        join(
            &self.base_url,
            &format!("{}/{client_id}/removal", self.routes.admin_clients),
        )
    }

    /// URL of one page of the notes that wait for the admin, at most `limit`.
    pub fn admin_outbox_url(&self, limit: u32) -> String {
        format!(
            "{}?limit={limit}",
            join(&self.base_url, &self.routes.admin_outbox)
        )
    }

    /// URL that acknowledges collected notes.
    pub fn admin_ack_url(&self) -> String {
        join(&self.base_url, &format!("{}/ack", self.routes.admin_outbox))
    }

    /// URL of the fleet view.
    pub fn admin_clients_url(&self) -> String {
        join(&self.base_url, &self.routes.admin_clients)
    }

    /// URL of the newest `limit` rows of one client's sync log. Check the
    /// client ID first: it becomes a path segment.
    pub fn admin_syncs_url(&self, client_id: &str, limit: u32) -> String {
        format!(
            "{}?limit={limit}",
            join(
                &self.base_url,
                &format!("{}/{client_id}/syncs", self.routes.admin_clients)
            )
        )
    }

    /// URL of the report of one client and of the newest `limit` lines of
    /// its run log. Check the client ID first: it becomes a path segment.
    pub fn admin_diagnostics_url(&self, client_id: &str, limit: u32) -> String {
        format!(
            "{}?limit={limit}",
            join(
                &self.base_url,
                &format!("{}/{client_id}/diagnostics", self.routes.admin_clients)
            )
        )
    }

    /// URL of the token endpoint, or `None` when no credential is configured.
    pub fn token_url(&self) -> Option<String> {
        self.credentials
            .as_ref()
            .map(|credentials| credentials.token_url(&self.routes.token))
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::config_for;
    use super::super::routes::Routes;
    use crate::provision;

    #[test]
    fn builds_the_expected_urls() {
        let config = config_for("https://api.example.test/v1/brainmaker");
        assert_eq!(
            config.latest_url(),
            "https://api.example.test/v1/brainmaker/content/latest"
        );
        assert_eq!(
            config.archive_url("a1b2c3d4"),
            "https://api.example.test/v1/brainmaker/content/a1b2c3d4.zip"
        );
        assert_eq!(
            config.software_url(),
            "https://api.example.test/v1/brainmaker/software/brainmaker"
        );
    }

    #[test]
    fn a_configured_route_replaces_the_default() {
        let mut config = config_for("https://api.example.test/v1/brainmaker");
        config.routes = Routes::load(|key| match key {
            provision::KEY_CONTENT_LATEST_PATH => Some("a/b/current".to_string()),
            provision::KEY_CONTENT_ARCHIVE_PATH => Some("/a/b/{hash}.bin".to_string()),
            provision::KEY_SOFTWARE_MANIFEST_PATH => Some("c/manifest".to_string()),
            provision::KEY_SOFTWARE_BINARY_PATH => {
                Some("c/bm-{version}-{platform}{ext}".to_string())
            }
            _ => None,
        })
        .unwrap();

        assert_eq!(
            config.latest_url(),
            "https://api.example.test/v1/brainmaker/a/b/current"
        );
        // A leading slash on the route does not double the separator.
        assert_eq!(
            config.archive_url("a1b2c3d4"),
            "https://api.example.test/v1/brainmaker/a/b/a1b2c3d4.bin"
        );
        assert_eq!(
            config.software_url(),
            "https://api.example.test/v1/brainmaker/c/manifest"
        );
        assert_eq!(
            config.binary_url("0.2.0", "linux-x86_64"),
            format!(
                "https://api.example.test/v1/brainmaker/c/bm-0.2.0-linux-x86_64{}",
                std::env::consts::EXE_SUFFIX
            )
        );
    }

    #[test]
    fn the_derived_binary_url_stays_under_the_base_url() {
        let config = config_for("https://api.example.test/v1/brainmaker");
        assert_eq!(
            config.binary_url("0.2.0", "darwin-arm64"),
            format!(
                "https://api.example.test/v1/brainmaker/software/brainmaker-0.2.0-darwin-arm64{}",
                std::env::consts::EXE_SUFFIX
            )
        );
    }
}
