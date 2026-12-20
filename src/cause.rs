// SPDX-License-Identifier: GPL-3.0-or-later

//! Why a step failed, as one word from a fixed list.
//!
//! # Why this exists
//!
//! An error is text for the person at the terminal. That text can name a URL
//! or a path, and it can hold words that a server chose, so it never leaves
//! the machine. The diagnostic report still needs the cause: an admin who
//! reads that the content step failed cannot tell a laptop that was offline
//! from a release that no key accepts.
//!
//! So each module has a type for its errors, and [`of`] reads the cause from
//! that type. Its match names every variant of every error that a step of the
//! run log can end with, and it has no arm for the rest. A new variant does
//! not compile until somebody decides its cause. See [`crate::diagnostics`]
//! for the report.
//!
//! No error type can be serialized. The report takes a [`Failure`], which
//! holds one word and one number.

use std::error::Error;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::auth::{AuthError, TokenError};
use crate::link::LinkError;
use crate::outbox::OutboxError;
use crate::remote::{RemoteError, RequestError};
use crate::removal::{self, OrderError, OrderReason};
use crate::selfupdate::UpdateError;
use crate::signature::{Reason, SignatureError};
use crate::sync::SyncError;

/// The cause of a failure. A report carries the word, and never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// No answer came: the connection, the name lookup, or the wait failed.
    Unreachable,
    /// The server answered with a status that is not a success.
    Http,
    /// The issuer refused the client credentials.
    Credentials,
    /// The issuer does not grant the scope that the step needs.
    Scope,
    /// No key that this binary trusts signed the document.
    Signature,
    /// The content release is not newer than the installed one.
    Order,
    /// Any other failure.
    Other,
}

/// A cause, and the HTTP status when the failure was an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    pub cause: Cause,
    pub status: Option<u16>,
}

impl Failure {
    /// A failure with a cause and no status.
    pub fn new(cause: Cause) -> Self {
        Self {
            cause,
            status: None,
        }
    }
}

/// The text of `error` and of each error under it, joined by colons: what a
/// person reads.
pub fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        let _ = write!(text, ": {error}");
        source = error.source();
    }
    text
}

/// Every error type that [`of`] reads a cause from.
///
/// A step of the run log ends with the first four. The others lie inside them.
#[derive(Debug, Clone, Copy)]
pub enum Fault<'a> {
    Sync(&'a SyncError),
    Outbox(&'a OutboxError),
    Link(&'a LinkError),
    Update(&'a UpdateError),
    Remote(&'a RemoteError),
    Request(&'a RequestError),
    Auth(&'a AuthError),
    Signature(&'a SignatureError),
    Order(&'a OrderError),
}

/// Lets [`of`] take a reference to the error type itself.
macro_rules! fault_from {
    ($($variant:ident($error:ty)),+ $(,)?) => {
        $(impl<'a> From<&'a $error> for Fault<'a> {
            fn from(error: &'a $error) -> Self {
                Self::$variant(error)
            }
        })+
    };
}

fault_from!(
    Sync(SyncError),
    Outbox(OutboxError),
    Link(LinkError),
    Update(UpdateError),
    Remote(RemoteError),
    Request(RequestError),
    Auth(AuthError),
    Signature(SignatureError),
    Order(OrderError),
);

/// The cause of `error`, and the status when the failure was an answer.
pub fn of<'a>(error: impl Into<Fault<'a>>) -> Failure {
    read(error.into())
}

/// The one place that gives an error its cause.
///
/// No match here has a wildcard. A variant that holds the error of a module
/// with no network in it, such as a [`crate::files::FileError`], is
/// [`Cause::Other`] as a whole.
fn read(fault: Fault<'_>) -> Failure {
    let other = Failure::new(Cause::Other);

    match fault {
        Fault::Sync(error) => match error {
            SyncError::Remote(error) => of(error),
            SyncError::NotNewer { .. } | SyncError::NoSequence { .. } => Failure::new(Cause::Order),
            SyncError::Busy { .. }
            | SyncError::Size { .. }
            | SyncError::Digest(_)
            | SyncError::Hash(_)
            | SyncError::Archive(_)
            | SyncError::File(_)
            | SyncError::State(_) => other,
        },
        Fault::Outbox(error) => match error {
            OutboxError::Remote(error) => of(error),
            OutboxError::File(_)
            | OutboxError::OperatorName { .. }
            | OutboxError::PushState(_)
            | OutboxError::NoFileName => other,
        },
        Fault::Link(error) => match error {
            LinkError::Role(error) => of(error),
            #[cfg(windows)]
            LinkError::NotLinked { .. } => other,
            LinkError::NoContent { .. }
            | LinkError::NoHome
            | LinkError::OwnPath(_)
            | LinkError::NoParent { .. }
            | LinkError::NoFileName { .. }
            | LinkError::ControlCharacter { .. }
            | LinkError::NotText { .. }
            | LinkError::TooManyLinks { .. }
            | LinkError::NotAnObject { .. }
            | LinkError::HooksNotAnObject { .. }
            | LinkError::NotAList { .. }
            | LinkError::DamagedBlock { .. }
            | LinkError::Entry(_)
            | LinkError::Json(_)
            | LinkError::File(_) => other,
        },
        Fault::Update(error) => match error {
            UpdateError::Remote(error) => of(error),
            UpdateError::Untrusted { source, .. } => of(source),
            UpdateError::Copy(error) => of(error),
            #[cfg(unix)]
            UpdateError::NotExecutable { .. } => other,
            UpdateError::Envelope { .. }
            | UpdateError::Manifest { .. }
            | UpdateError::InvalidVersion { .. }
            | UpdateError::NoBuildToReinstall { .. }
            | UpdateError::NoBuild { .. }
            | UpdateError::Digest(_)
            | UpdateError::File(_)
            | UpdateError::Busy { .. }
            | UpdateError::NoExecutable(_)
            | UpdateError::NoParent
            | UpdateError::NotWritable { .. }
            | UpdateError::DoesNotRun { .. }
            | UpdateError::Exited { .. }
            | UpdateError::OtherVersion { .. } => other,
        },
        Fault::Remote(error) => remote(error),
        Fault::Request(error) => request(error),
        Fault::Auth(error) => token(&error.reason),
        Fault::Signature(error) => match &error.reason {
            Reason::NoTrustedKey | Reason::Untrusted => Failure::new(Cause::Signature),
            Reason::Malformed(_) | Reason::UnusableKey { .. } => other,
        },
        // An order comes in an answer with the status 410. Every failure of
        // its signature is a signature to the admin, who reads the two.
        Fault::Order(error) => match &error.reason {
            OrderReason::Signature(_) => answered(Cause::Signature, removal::GONE),
            OrderReason::Payload(_)
            | OrderReason::UnknownOrder
            | OrderReason::Time
            | OrderReason::OtherClient => answered(Cause::Other, removal::GONE),
        },
    }
}

/// The part of [`read`] for a request and its answer.
fn remote(error: &RemoteError) -> Failure {
    match error {
        RemoteError::Auth(error) => of(error),
        RemoteError::Request { reason, .. } => of(reason),
        RemoteError::Report { source, .. } => of(source.as_ref()),
        RemoteError::Untrusted { source, .. } => of(source),
        RemoteError::Body { .. } => Failure::new(Cause::Unreachable),
        RemoteError::Shape { .. }
        | RemoteError::Unsigned { .. }
        | RemoteError::Release { .. }
        | RemoteError::Hash(_)
        | RemoteError::Digest(_)
        | RemoteError::EmptyRelease
        | RemoteError::ReleaseTooLarge { .. }
        | RemoteError::File(_)
        | RemoteError::TooLarge { .. }
        | RemoteError::Empty { .. } => Failure::new(Cause::Other),
    }
}

/// The part of [`read`] for the reason why a request failed.
fn request(error: &RequestError) -> Failure {
    match error {
        RequestError::Status { status, .. } => answered(Cause::Http, *status),
        RequestError::Order(error) => of(error),
        RequestError::TimedOut | RequestError::HostNotFound | RequestError::Transport(_) => {
            Failure::new(Cause::Unreachable)
        }
    }
}

/// The part of [`read`] for a token that the issuer did not give.
fn token(reason: &TokenError) -> Failure {
    match reason {
        TokenError::InvalidScope { .. } => Failure::new(Cause::Scope),
        TokenError::Rejected { status, .. } => answered(Cause::Credentials, *status),
        TokenError::Status { status, .. } => answered(Cause::Http, *status),
        TokenError::TimedOut
        | TokenError::HostNotFound
        | TokenError::Transport(_)
        | TokenError::Body(_) => Failure::new(Cause::Unreachable),
        TokenError::Shape(_)
        | TokenError::BareString
        | TokenError::TokenType { .. }
        | TokenError::Empty
        | TokenError::TooLong { .. }
        | TokenError::Unsendable => Failure::new(Cause::Other),
    }
}

/// A failure that was an answer with `status`.
fn answered(cause: Cause, status: u16) -> Failure {
    Failure {
        cause,
        status: Some(status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::auth::SCOPE_OUTBOX_WRITE;

    /// An answer to a request, with the URL around it.
    fn answer(status: u16) -> RemoteError {
        RemoteError::Request {
            action: "read",
            url: "the route".to_string(),
            reason: RequestError::Status {
                status,
                scope: "sync".to_string(),
                message: None,
            },
        }
    }

    fn token(reason: TokenError) -> AuthError {
        AuthError {
            url: "the issuer".to_string(),
            reason,
        }
    }

    #[test]
    fn an_error_prints_its_text_and_every_error_under_it() {
        let error = SyncError::from(answer(503));
        assert_eq!(
            chain(&error),
            "cannot read the route: the server returned HTTP 503"
        );
        assert_eq!(
            chain(&RequestError::TimedOut),
            "the request timed out",
            "an error with no other one under it prints alone"
        );
    }

    #[test]
    fn the_cause_is_read_through_every_error_around_it() {
        let status = Failure {
            cause: Cause::Http,
            status: Some(503),
        };
        assert_eq!(of(&SyncError::from(answer(503))), status);
        assert_eq!(of(&OutboxError::from(answer(503))), status);
        assert_eq!(of(&UpdateError::from(answer(503))), status);

        let refused = token(TokenError::Rejected {
            status: 401,
            scope: "sync".to_string(),
            message: None,
        });
        let credentials = Failure {
            cause: Cause::Credentials,
            status: Some(401),
        };
        assert_eq!(of(&refused), credentials);
        assert_eq!(
            of(&SyncError::from(RemoteError::from(refused))),
            credentials
        );

        let unsigned = crate::signature::verify_content(b"payload", &"0".repeat(128)).unwrap_err();
        let release = RemoteError::Untrusted {
            url: "the route".to_string(),
            source: unsigned,
        };
        assert_eq!(
            of(&SyncError::from(release)),
            Failure::new(Cause::Signature)
        );
    }

    #[test]
    fn an_error_with_no_cause_of_its_own_reads_as_other() {
        assert_eq!(
            of(&SyncError::Busy {
                root: "the root".into()
            }),
            Failure::new(Cause::Other)
        );
        assert_eq!(
            of(&crate::signature::verify(b"payload", "zz").unwrap_err()),
            Failure::new(Cause::Other),
            "a malformed signature is not one that no key accepts"
        );
    }

    #[test]
    fn a_refused_scope_and_a_transport_error_have_their_own_words() {
        let scope = token(TokenError::InvalidScope {
            scope: SCOPE_OUTBOX_WRITE.to_string(),
        });
        assert_eq!(of(&scope), Failure::new(Cause::Scope));

        let transport = RemoteError::Request {
            action: "read",
            url: "the route".to_string(),
            reason: RequestError::Transport(ureq::Error::ConnectionFailed),
        };
        assert_eq!(of(&transport), Failure::new(Cause::Unreachable));
    }

    #[test]
    fn an_order_that_this_client_refuses_carries_the_status_of_its_answer() {
        for (reason, cause) in [
            (OrderReason::OtherClient, Cause::Other),
            (OrderReason::UnknownOrder, Cause::Other),
            (OrderReason::Time, Cause::Other),
            (
                OrderReason::Signature(crate::signature::verify_removal(b"x", "zz").unwrap_err()),
                Cause::Signature,
            ),
        ] {
            let error = RemoteError::Request {
                action: "read",
                url: "the route".to_string(),
                reason: RequestError::from(OrderError { reason }),
            };
            assert_eq!(
                of(&error),
                Failure {
                    cause,
                    status: Some(410)
                }
            );
        }
    }

    #[test]
    fn a_cause_is_written_as_one_lowercase_word() {
        assert_eq!(
            serde_json::to_string(&Cause::Unreachable).unwrap(),
            "\"unreachable\""
        );
        assert_eq!(
            serde_json::from_str::<Cause>("\"credentials\"").unwrap(),
            Cause::Credentials
        );
        assert!(serde_json::from_str::<Cause>("\"a free text\"").is_err());
    }
}
