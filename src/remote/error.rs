// SPDX-License-Identifier: GPL-3.0-or-later

//! The errors of the two APIs: a request that failed, and an answer that this
//! client cannot use.

use thiserror::Error;

use crate::auth::{AuthError, appended};
use crate::cause;
use crate::config::{CLIENT_ID_ENV, InvalidHash, MAX_ARCHIVE_BYTES};
use crate::digest::DigestError;
use crate::files::FileError;
use crate::removal::OrderError;
use crate::signature::SignatureError;

/// A request that failed, or an answer that this client cannot use.
#[derive(Debug, Error)]
pub enum RemoteError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    /// `action` is what the request does, as the words between `cannot` and
    /// the URL.
    #[error("cannot {action} {url}")]
    Request {
        action: &'static str,
        url: String,
        #[source]
        reason: RequestError,
    },
    #[error("cannot read the response body from {url}")]
    Body { url: String, source: ureq::Error },
    /// `expected` names what the body holds when the server works.
    #[error("{url} did not return {expected}")]
    Shape {
        url: String,
        expected: &'static str,
        source: serde_json::Error,
    },
    #[error(
        "{url} returned no signed content release. This brainmaker installs only signed \
         content, and the server published an unsigned release. Publish it again with a \
         signature, or ask whoever runs the server to."
    )]
    Unsigned { url: String },
    #[error("cannot trust the content release from {url}")]
    Untrusted { url: String, source: SignatureError },
    #[error("the signed content release from {url} is not usable")]
    Release {
        url: String,
        source: serde_json::Error,
    },
    #[error(transparent)]
    Hash(#[from] InvalidHash),
    #[error(transparent)]
    Digest(#[from] DigestError),
    #[error("the content release claims a size of 0 bytes")]
    EmptyRelease,
    #[error("the content release claims {size} bytes, past the limit of {MAX_ARCHIVE_BYTES}")]
    ReleaseTooLarge { size: u64 },
    #[error(transparent)]
    File(#[from] FileError),
    #[error("the body of {url} is larger than the limit of {limit} bytes")]
    TooLarge { url: String, limit: u64 },
    #[error("the body of {url} is empty")]
    Empty { url: String },
    /// `report` names the report that could not go.
    #[error("cannot send {report}")]
    Report {
        report: &'static str,
        source: Box<RemoteError>,
    },
}

impl RemoteError {
    /// The status of the answer, when the server answered with one that is
    /// not a success.
    pub fn status(&self) -> Option<u16> {
        cause::of(self).status
    }

    /// True when the issuer does not grant the scope that the request needs.
    pub fn is_invalid_scope(&self) -> bool {
        matches!(self, Self::Auth(error) if error.is_invalid_scope())
    }
}

/// Why a request failed.
#[derive(Debug, Error)]
pub enum RequestError {
    #[error("the request timed out")]
    TimedOut,
    #[error("cannot resolve the host name")]
    HostNotFound,
    #[error(transparent)]
    Transport(ureq::Error),
    /// The answer has a status that is not a success. `scope` is the scope of
    /// the token that the request carried.
    #[error(
        "{}{}",
        match *status {
            401 | 403 => format!(
                "the server rejected the request with HTTP {status}; check that {CLIENT_ID_ENV} \
                 is configured, and that the client may read this route with the scope {scope}"
            ),
            404 => "the server returned HTTP 404 Not Found".to_string(),
            _ => format!("the server returned HTTP {status}"),
        },
        appended(message.as_deref())
    )]
    Status {
        status: u16,
        scope: String,
        /// The server's own explanation, as one line of printable text.
        message: Option<String>,
    },
    /// The answer carries a removal order that this client does not obey.
    #[error(transparent)]
    Order(#[from] OrderError),
}
