// SPDX-License-Identifier: GPL-3.0-or-later

//! What the client-credentials grant needs, and the checks on each value.

use thiserror::Error;

use crate::auth;
use crate::url::{self, BaseUrlError};

use super::routes::join;
use super::{CLIENT_ID_ENV, CLIENT_SECRET_ENV, JWT_ENDPOINT_ENV};

/// A credential that cannot be sent. No variant holds the value.
#[derive(Debug, Error)]
pub enum CredentialError {
    #[error(transparent)]
    Endpoint(#[from] BaseUrlError),
    #[error("{key} is empty")]
    Empty { key: &'static str },
    #[error("{key} holds a character that brainmaker cannot send in a header")]
    Unsendable { key: &'static str },
    #[error(
        "{CLIENT_ID_ENV} holds a colon. HTTP Basic separates the client identifier \
         from the client secret with a colon, so an identifier that holds one cannot \
         be sent."
    )]
    Colon,
}

/// What the client-credentials grant needs.
///
/// The struct holds the client secret, so its [`std::fmt::Debug`] output names
/// no value.
#[derive(Clone)]
pub struct Credentials {
    jwt_endpoint: String,
    pub(super) client_id: String,
    pub(super) client_secret: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("jwt_endpoint", &self.jwt_endpoint)
            .field("client_id", &"<redacted>")
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

impl Credentials {
    /// Checks the three values and keeps them.
    ///
    /// The client identifier and the client secret go into an `Authorization`
    /// header, so both must hold printable ASCII only. HTTP Basic separates the
    /// two with a colon, so the identifier must hold no colon.
    pub fn new(
        jwt_endpoint: &str,
        client_id: String,
        client_secret: String,
    ) -> Result<Self, CredentialError> {
        let jwt_endpoint = jwt_endpoint.trim().to_string();
        url::check_base_url(JWT_ENDPOINT_ENV, &jwt_endpoint)?;

        check_credential_value(CLIENT_ID_ENV, &client_id)?;
        check_credential_value(CLIENT_SECRET_ENV, &client_secret)?;
        if client_id.contains(':') {
            return Err(CredentialError::Colon);
        }

        Ok(Self {
            jwt_endpoint,
            client_id,
            client_secret,
        })
    }

    /// URL of the token endpoint, for the configured route.
    pub fn token_url(&self, route: &str) -> String {
        join(&self.jwt_endpoint, route)
    }

    /// The `Authorization` header value for the token request.
    pub fn basic_header(&self) -> String {
        let pair = format!("{}:{}", self.client_id, self.client_secret);
        format!("Basic {}", auth::base64(pair.as_bytes()))
    }

    /// True when `client_id` is the identifier of this client.
    ///
    /// A removal order names one client. The comparison stays here, so the
    /// identifier itself never leaves this struct.
    pub fn is_client(&self, client_id: &str) -> bool {
        self.client_id == client_id
    }
}

/// Fails for a credential value that we must not put in a header.
fn check_credential_value(key: &'static str, value: &str) -> Result<(), CredentialError> {
    if value.is_empty() {
        return Err(CredentialError::Empty { key });
    }
    if !value.chars().all(|c| matches!(c, ' '..='~')) {
        return Err(CredentialError::Unsendable { key });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::credentials_for;
    use super::super::routes::DEFAULT_TOKEN_PATH;
    use super::*;

    #[test]
    fn the_credentials_debug_output_never_shows_the_secret() {
        let credentials = credentials_for("https://api.example.test/swetsi/v1/");
        let shown = format!("{credentials:?}");
        assert!(!shown.contains("super-secret-value"), "got {shown}");
        assert!(!shown.contains("the-client-id"), "got {shown}");
    }

    #[test]
    fn appends_the_token_route_to_the_endpoint() {
        // The endpoint arrives with or without a trailing slash, and both give
        // one token URL.
        assert_eq!(
            credentials_for("https://api.example.test/swetsi/v1/").token_url(DEFAULT_TOKEN_PATH),
            "https://api.example.test/swetsi/v1/oauth2/token"
        );
        assert_eq!(
            credentials_for("https://api.example.test/swetsi/v1").token_url(DEFAULT_TOKEN_PATH),
            "https://api.example.test/swetsi/v1/oauth2/token"
        );
    }

    #[test]
    fn builds_the_basic_header() {
        let credentials = Credentials::new(
            "https://api.example.test/swetsi/v1/",
            "id".to_string(),
            "secret".to_string(),
        )
        .unwrap();
        // base64("id:secret")
        assert_eq!(credentials.basic_header(), "Basic aWQ6c2VjcmV0");
    }

    #[test]
    fn rejects_a_credential_that_cannot_be_sent() {
        let endpoint = "https://api.example.test/swetsi/v1/";
        // HTTP Basic separates the two values with a colon.
        assert!(Credentials::new(endpoint, "id:with:colon".to_string(), "s".to_string()).is_err());
        // A line feed would let the value write a further header.
        assert!(Credentials::new(endpoint, "id".to_string(), "a\r\nb".to_string()).is_err());
        assert!(Credentials::new(endpoint, "id".to_string(), String::new()).is_err());
    }

    #[test]
    fn rejects_a_plain_jwt_endpoint_that_leaves_this_machine() {
        assert!(
            Credentials::new(
                "http://api.example.test/swetsi/v1/",
                "id".to_string(),
                "secret".to_string(),
            )
            .is_err()
        );
        assert!(
            Credentials::new(
                "http://localhost:8080/swetsi/v1/",
                "id".to_string(),
                "secret".to_string(),
            )
            .is_ok()
        );
    }
}
