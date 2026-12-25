// SPDX-License-Identifier: GPL-3.0-or-later

//! HTTP access to the content API and to the software API, the two requests
//! of the outbox, which are one note sent and the operator asked for, and the
//! two reports: the diagnostic report and the removal report.
//!
//! Text that the server sends can reach the terminal, a file under the root,
//! or Claude's context. [`printable`] removes its control characters first.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use ureq::RequestBuilder;
use ureq::config::RedirectAuthHeaders;
use ureq::typestate::WithBody;

use crate::auth;
use crate::config::{Config, MAX_ARCHIVE_BYTES, validate_hash};
use crate::files::FileContext;
use crate::removal;

mod error;

pub use error::{RemoteError, RequestError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const TEXT_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(5);
const USER_AGENT: &str = concat!("brainmaker/", env!("CARGO_PKG_VERSION"));

/// How many redirects one request follows before it fails, unless it goes
/// through [`without_redirects`].
const MAX_REDIRECTS: u32 = 10;

/// Largest error body this client reads before it gives up on a message.
const MAX_ERROR_BODY: u64 = 4 * 1024;

/// Longest server message this client prints, in characters.
const MAX_MESSAGE_CHARS: usize = 200;

/// Largest answer to a note or to `whoami` that this client reads.
const MAX_ANSWER_BYTES: u64 = 64 * 1024;

/// How long the diagnostic report may take in all. It is shorter than
/// [`TEXT_TIMEOUT`], because the report shares the time of the `SessionStart`
/// hook with the sync, and nothing waits for its answer.
const REPORT_TIMEOUT: Duration = Duration::from_secs(10);

/// Puts the action and the URL around the reason of a failed request.
trait RequestContext<T> {
    fn request(self, action: &'static str, url: &str) -> Result<T, RemoteError>;
}

impl<T> RequestContext<T> for Result<T, RequestError> {
    fn request(self, action: &'static str, url: &str) -> Result<T, RemoteError> {
        self.map_err(|reason| RemoteError::Request {
            action,
            url: url.to_string(),
            reason,
        })
    }
}

/// Body that both APIs return on a failure.
///
/// Synapsis answers `{"error": "..."}`. An `OAuth2` endpoint answers
/// `{"error": "invalid_client"}`, and it may add an `error_description`.
#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: String,
    error_description: Option<String>,
}

/// Body of `GET {base}/content/latest`.
///
/// `payload` and `signature` form the same envelope the software manifest
/// uses, and the signature covers exactly the `payload` bytes. The route also
/// carries a bare `hash`, which a client older than the signing change reads;
/// this client ignores it and takes the hash from the signed payload, so a
/// server cannot point it at one archive while signing another.
#[derive(Debug, Deserialize)]
struct LatestBody {
    payload: Option<String>,
    signature: Option<String>,
}

/// What `{base}/content/latest` holds for this client.
#[derive(Debug, Clone)]
pub enum Latest {
    /// The release to install.
    Release(ContentRelease),
    /// No release. The server answered `410 Gone` with a removal order that
    /// a trusted key signed for this client. See [`crate::removal`].
    Removal(removal::Order),
}

/// The signed description of one content release.
///
/// It carries no URL, for the same reason the software manifest carries none:
/// the client derives the download address from its own base URL, so a signed
/// document cannot move the download to another host.
///
/// It carries a sequence, which lets the client refuse a release that was
/// signed before the one it holds. A signature proves who made a release, and
/// not when.
#[derive(Debug, Clone, Deserialize)]
pub struct ContentRelease {
    /// Short name of the release, which is also its archive name.
    pub hash: String,
    /// SHA-256 of the archive, as 64 hexadecimal characters.
    pub sha256: String,
    /// Size of the archive in bytes.
    pub size_bytes: u64,
    /// Order of this release among all releases, higher for a later one.
    ///
    /// A release from a signer older than this field carries none.
    #[serde(default)]
    pub sequence: Option<u64>,
}

/// Reads the latest content release, and checks its signature.
///
/// The check runs over the served bytes before anything parses them, so no
/// JSON canonicalisation rule takes part in the security argument. A release
/// that no compiled-in key accepts stops here, and nothing downloads.
///
/// `reported` holds the headers in which the client reports itself: its
/// platform, its installed content, and the notes waiting. The server records
/// them as reported, and nothing it serves depends on them.
///
/// A `410 Gone` answer can hold a removal order in place of a release. The
/// function returns [`Latest::Removal`] only for an order that
/// [`removal::read`] accepts. An order that it refuses is an error, and so is
/// a 410 with no order in it.
pub fn latest_release(config: &Config, reported: &[(&str, String)]) -> Result<Latest, RemoteError> {
    let url = config.latest_url();
    let mut response = get(config, &url, reported, auth::SCOPE_SYNC)?;

    if response.status().as_u16() == removal::GONE {
        // The body is read once here: it holds the order, or the server's
        // own message.
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_to_string()
            .unwrap_or_default();
        let read = match removal::envelope_in(&body) {
            Some(envelope) => removal::read(config, &envelope)
                .map(Latest::Removal)
                .map_err(RequestError::from),
            None => Err(RequestError::Status {
                status: removal::GONE,
                scope: auth::SCOPE_SYNC.to_string(),
                message: message_from_body(&body),
            }),
        };
        return read.request("read", &url);
    }

    check_status(&mut response, auth::SCOPE_SYNC).request("read", &url)?;
    let body = body_text(&mut response, &url, crate::config::MAX_MANIFEST_BYTES)?;

    let latest: LatestBody = parsed(&body, &url, "a JSON object")?;

    let (Some(payload), Some(signature)) = (latest.payload, latest.signature) else {
        return Err(RemoteError::Unsigned { url });
    };

    if let Err(source) = crate::signature::verify_content(payload.as_bytes(), &signature) {
        return Err(RemoteError::Untrusted { url, source });
    }

    let release: ContentRelease =
        serde_json::from_str(&payload).map_err(|source| RemoteError::Release { url, source })?;

    validate_hash(&release.hash)?;
    crate::digest::checked_sha256(&release.sha256, "the content release")?;
    if release.size_bytes == 0 {
        return Err(RemoteError::EmptyRelease);
    }
    if release.size_bytes > MAX_ARCHIVE_BYTES {
        return Err(RemoteError::ReleaseTooLarge {
            size: release.size_bytes,
        });
    }

    Ok(Latest::Release(release))
}

/// Downloads the archive for `hash` to `dest`.
///
/// The download streams to disk, and it stops at [`MAX_ARCHIVE_BYTES`].
/// Returns the number of bytes written.
pub fn download_archive(config: &Config, hash: &str, dest: &Path) -> Result<u64, RemoteError> {
    validate_hash(hash)?;
    let url = config.archive_url(hash);
    download(config, &url, dest, MAX_ARCHIVE_BYTES)
}

/// Reads a URL as text, with a `sync` token.
///
/// The response stops at `limit` bytes.
pub fn fetch_text(config: &Config, url: &str, limit: u64) -> Result<String, RemoteError> {
    get_text(config, url, limit, &[], auth::SCOPE_SYNC)
}

/// Reads a URL as text, with an `outbox:read` token. The admin commands read
/// through this.
pub fn fetch_admin(config: &Config, url: &str, limit: u64) -> Result<String, RemoteError> {
    get_text(config, url, limit, &[], auth::SCOPE_OUTBOX_READ)
}

/// Posts a JSON body with an `outbox:read` token, and returns the answer as
/// text. A status outside 2xx is an error.
pub fn post_admin(
    config: &Config,
    url: &str,
    body: &str,
    limit: u64,
) -> Result<String, RemoteError> {
    send_admin(config, false, url, body, limit)
}

/// Puts a JSON body with an `outbox:read` token, and returns the answer as
/// text. A status outside 2xx is an error. `admin retire` stores a removal
/// order through this.
pub fn put_admin(
    config: &Config,
    url: &str,
    body: &str,
    limit: u64,
) -> Result<String, RemoteError> {
    send_admin(config, true, url, body, limit)
}

/// Sends a JSON body with an `outbox:read` token, as a `PUT` when `put` is
/// true and as a `POST` otherwise.
fn send_admin(
    config: &Config,
    put: bool,
    url: &str,
    body: &str,
    limit: u64,
) -> Result<String, RemoteError> {
    let agent = build_agent(TEXT_TIMEOUT);
    let (request, action) = if put {
        (agent.put(url), "put to")
    } else {
        (agent.post(url), "post to")
    };
    let mut request = without_redirects(request)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json");
    if let Some(token) = auth::bearer(config, auth::SCOPE_OUTBOX_READ)? {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request.send(body).map_err(describe).request(action, url)?;
    check_status(&mut response, auth::SCOPE_OUTBOX_READ).request(action, url)?;
    body_text(&mut response, url, limit)
}

/// Sends a `GET` with a token for `scope` and the extra `headers`, and returns
/// the response, whatever its status. A failure to reach the server is an
/// error.
fn get(
    config: &Config,
    url: &str,
    headers: &[(&str, String)],
    scope: &str,
) -> Result<ureq::http::Response<ureq::Body>, RemoteError> {
    let agent = build_agent(TEXT_TIMEOUT);
    let mut request = agent.get(url);
    if let Some(token) = auth::bearer(config, scope)? {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    for (name, value) in headers {
        request = request.header(*name, value);
    }

    request.call().map_err(describe).request("read", url)
}

/// Reads a URL as text with a token for `scope`, and the extra `headers`.
fn get_text(
    config: &Config,
    url: &str,
    limit: u64,
    headers: &[(&str, String)],
    scope: &str,
) -> Result<String, RemoteError> {
    let mut response = get(config, url, headers, scope)?;

    check_status(&mut response, scope).request("read", url)?;

    body_text(&mut response, url, limit)
}

/// Reads the body of `response` as text. It fails past `limit` bytes.
fn body_text(
    response: &mut ureq::http::Response<ureq::Body>,
    url: &str,
    limit: u64,
) -> Result<String, RemoteError> {
    match response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
    {
        Ok(body) => Ok(body),
        Err(ureq::Error::BodyExceedsLimit(_)) => Err(RemoteError::TooLarge {
            url: url.to_string(),
            limit,
        }),
        Err(source) => Err(RemoteError::Body {
            url: url.to_string(),
            source,
        }),
    }
}

/// Parses a body that `url` returned. `expected` names its shape in the error.
pub fn parsed<T: serde::de::DeserializeOwned>(
    body: &str,
    url: &str,
    expected: &'static str,
) -> Result<T, RemoteError> {
    serde_json::from_str(body).map_err(|source| RemoteError::Shape {
        url: url.to_string(),
        expected,
        source,
    })
}

/// Streams a URL to `dest`.
///
/// The download stops at `limit` bytes, and it fails when the body is larger.
/// On every failure after the file was created, the file is removed.
/// Returns the number of bytes written.
pub fn download(config: &Config, url: &str, dest: &Path, limit: u64) -> Result<u64, RemoteError> {
    let agent = build_agent(DOWNLOAD_TIMEOUT);
    let mut request = agent.get(url);
    if let Some(token) = auth::bearer(config, auth::SCOPE_SYNC)? {
        request = request.header("Authorization", format!("Bearer {token}"));
    }

    let mut response = request.call().map_err(describe).request("download", url)?;

    // Before the file is created, so that an error body never lands in `dest`.
    check_status(&mut response, auth::SCOPE_SYNC).request("download", url)?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).at("create the directory", parent)?;
    }

    let file = File::create(dest).at("create", dest)?;
    let mut writer = BufWriter::new(file);

    // The library accepts a body of exactly `limit` bytes, and it reports a
    // longer one as an error. It counts the bytes after it expands a
    // compressed body. The code below turns that error into a message about
    // size.
    let mut reader = response.body_mut().with_config().limit(limit).reader();

    let written = match io::copy(&mut reader, &mut writer) {
        Ok(written) => written,
        Err(error) => {
            // Close the file before it is removed, so that no partial body stays.
            drop(writer);
            let _ = std::fs::remove_file(dest);
            if passed_the_limit(&error) {
                return Err(RemoteError::TooLarge {
                    url: url.to_string(),
                    limit,
                });
            }
            return Err(error).at("write the download to", dest)?;
        }
    };

    writer
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
        .at("flush", dest)
        .and_then(|file| file.sync_all().at("sync", dest))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(dest);
        })?;

    if written == 0 {
        let _ = std::fs::remove_file(dest);
        return Err(RemoteError::Empty {
            url: url.to_string(),
        });
    }

    Ok(written)
}

/// What the server answered to one note: the status, and the body as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub body: String,
}

/// Sends one note, and returns the server's answer, whatever its status.
///
/// `token` is an `outbox:write` token, or `None` when no credential is
/// configured. The caller checks `name` first: it becomes a path segment. A
/// failure to reach the server is an error; every status is an answer.
pub fn post_note(
    config: &Config,
    name: &str,
    note: &[u8],
    token: Option<&str>,
) -> Result<Answer, RemoteError> {
    let url = config.outbox_url(name);
    let agent = build_agent(TEXT_TIMEOUT);
    let mut request = without_redirects(agent.post(&url))
        .header("Content-Type", "text/markdown; charset=utf-8")
        .header("Accept", "application/json");
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request
        .send(note)
        .map_err(describe)
        .request("send the note to", &url)?;
    let status = response.status().as_u16();
    // A body that cannot be read reads as empty. The status still counts, but
    // an empty body never proves that the server holds the note.
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER_BYTES)
        .read_to_string()
        .unwrap_or_default();
    Ok(Answer { status, body })
}

/// Body of `GET {base}/whoami`. The server sends the client ID and the display
/// name too, and this client reads neither.
#[derive(Debug, Deserialize)]
struct Whoami {
    operator: Option<String>,
}

/// Asks the server which operator this client belongs to, with a `sync`
/// token. `None` means that the server names none: nobody registered the
/// client, or it is retired.
pub fn whoami(config: &Config) -> Result<Option<String>, RemoteError> {
    let url = config.whoami_url();
    let body = fetch_text(config, &url, MAX_ANSWER_BYTES)?;
    let whoami: Whoami = parsed(&body, &url, "the expected JSON object")?;
    Ok(whoami.operator)
}

/// Sends the diagnostic report, and returns the server's answer, whatever its
/// status.
///
/// `token` is a `sync` token, or `None` when no credential is configured. A
/// failure to reach the server is an error; every status is an answer. The
/// caller reads the status alone: nothing in the answer changes what this
/// client does.
pub fn post_diagnostics(
    config: &Config,
    report: &str,
    token: Option<&str>,
) -> Result<Answer, RemoteError> {
    post_report(&config.diagnostics_url(), report, token).map_err(|source| RemoteError::Report {
        report: "the diagnostic report",
        source: Box::new(source),
    })
}

/// Sends the removal report, and returns the server's answer, whatever its
/// status.
///
/// `token` is the `sync` token of the run. The caller reads nothing of the
/// answer: brainmaker is removed by then, whatever the server says.
pub fn post_removal_report(
    config: &Config,
    report: &str,
    token: Option<&str>,
) -> Result<Answer, RemoteError> {
    post_report(&config.removal_report_url(), report, token).map_err(|source| RemoteError::Report {
        report: "the removal report",
        source: Box::new(source),
    })
}

/// Posts one report as JSON to `url`, inside [`REPORT_TIMEOUT`].
fn post_report(url: &str, report: &str, token: Option<&str>) -> Result<Answer, RemoteError> {
    let agent = build_agent(REPORT_TIMEOUT);
    let mut request = without_redirects(agent.post(url))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json");
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request
        .send(report)
        .map_err(describe)
        .request("post to", url)?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER_BYTES)
        .read_to_string()
        .unwrap_or_default();
    Ok(Answer { status, body })
}

/// Removes every control character from text that the server sent, and every
/// character that changes the direction of the text around it.
///
/// That text can reach the terminal, a file, or Claude's context. A control
/// character there could move the cursor, rewrite a line, or hide the rest.
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

/// True when `error` is the HTTP client's report that the body passed the
/// limit it was given.
fn passed_the_limit(error: &io::Error) -> bool {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
        .is_some_and(|inner| matches!(inner, ureq::Error::BodyExceedsLimit(_)))
}

/// Builds an agent with this client's timeouts and user agent.
pub fn build_agent(total_timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(total_timeout))
        .user_agent(USER_AGENT)
        // Hand a non-2xx response back as a value rather than an error. ureq
        // drops the body when it makes the status an error, and that body is
        // the only place the server says why. See `check_status`, and see
        // `auth::request_token`, which reads the same agent's failures.
        .http_status_as_error(false)
        // Every request carries a credential, so a redirect never does. This
        // and the number of redirects are the library's defaults. They are
        // stated here so that a new version cannot change them.
        .redirect_auth_headers(RedirectAuthHeaders::Never)
        .max_redirects(MAX_REDIRECTS)
        .build();
    ureq::Agent::new_with_config(config)
}

/// Makes a request that carries a body follow no redirect, so its caller gets
/// the 3xx answer itself.
///
/// On a 301, 302, or 303, ureq sends a `GET` without the body. The answer to
/// that `GET` says nothing about whether the server took the body.
fn without_redirects(request: RequestBuilder<WithBody>) -> RequestBuilder<WithBody> {
    request.config().max_redirects(0).build()
}

/// Fails when the response carries a status outside 2xx.
///
/// The message names the status and, when the server sent one, the server's
/// own explanation. A 404 from the content route then reads
/// `no content release is published` rather than the bare status, which tells
/// an operator that the server is reachable and simply empty. `scope` is the
/// scope of the token that the request carried.
fn check_status(
    response: &mut ureq::http::Response<ureq::Body>,
    scope: &str,
) -> Result<(), RequestError> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }

    Err(RequestError::Status {
        status: status.as_u16(),
        scope: scope.to_string(),
        message: server_message(response),
    })
}

/// Reads the message a failed response carries, if it carries one.
fn server_message(response: &mut ureq::http::Response<ureq::Body>) -> Option<String> {
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_ERROR_BODY)
        .read_to_string()
        .ok()?;
    message_from_body(&body)
}

/// Pulls a one-line message out of an error body.
///
/// A body that parses as [`ErrorBody`] yields its fields. Anything else is
/// returned as it stands, so a proxy's plain-text or HTML page still reaches
/// the operator. The result holds no newline and no control character, and it
/// stops at [`MAX_MESSAGE_CHARS`], because it is appended to a one-line error.
pub fn message_from_body(body: &str) -> Option<String> {
    let text = match serde_json::from_str::<ErrorBody>(body) {
        Ok(parsed) => match parsed.error_description {
            Some(description) => format!("{}: {}", parsed.error, description),
            None => parsed.error,
        },
        Err(_) => body.to_string(),
    };

    // The whitespace goes first, so a line break becomes a space rather than
    // nothing, and then every other control character goes.
    let collapsed = printable(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    if collapsed.is_empty() {
        return None;
    }

    if collapsed.chars().count() > MAX_MESSAGE_CHARS {
        let head: String = collapsed.chars().take(MAX_MESSAGE_CHARS).collect();
        return Some(format!("{head}..."));
    }
    Some(collapsed)
}

/// Turns a ureq error into a message that names the cause.
///
/// A status no longer reaches here: the agent takes one as a value, and
/// [`check_status`] reports it. What is left is a transport failure.
fn describe(error: ureq::Error) -> RequestError {
    match error {
        ureq::Error::Timeout(_) => RequestError::TimedOut,
        ureq::Error::HostNotFound => RequestError::HostNotFound,
        other => RequestError::Transport(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cause::{self, Cause, chain};
    use crate::testutil::{Route, Server, Signer, temp_dir};

    /// A release the client would accept, as JSON.
    fn release(hash: &str, sha256: &str, size: u64) -> String {
        format!(r#"{{"hash":"{hash}","sha256":"{sha256}","size_bytes":{size}}}"#)
    }

    #[test]
    fn reads_a_well_formed_content_release() {
        let text = release("25c60772", &"a".repeat(64), 1_152_003);
        let parsed: ContentRelease = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.hash, "25c60772");
        assert_eq!(parsed.size_bytes, 1_152_003);
    }

    #[test]
    fn a_release_carries_no_url() {
        // The client derives the address from its own base URL. An extra field
        // is ignored rather than trusted, which this pins.
        let text = r#"{"hash":"25c60772","sha256":"aa","size_bytes":1,"url":"http://evil"}"#;
        let parsed: ContentRelease = serde_json::from_str(text).unwrap();
        assert_eq!(parsed.hash, "25c60772");
    }

    #[test]
    fn the_latest_body_needs_both_envelope_fields() {
        let both: LatestBody =
            serde_json::from_str(r#"{"hash":"25c60772","payload":"{}","signature":"ab"}"#).unwrap();
        assert!(both.payload.is_some() && both.signature.is_some());

        // The shape an older server returns. Both fields are absent, and
        // `latest_release` refuses it rather than installing unsigned content.
        let old: LatestBody = serde_json::from_str(r#"{"hash":"25c60772"}"#).unwrap();
        assert!(old.payload.is_none() && old.signature.is_none());
    }

    #[test]
    fn reads_the_error_field_that_synapsis_returns() {
        let body = r#"{"error": "no content release is published"}"#;
        assert_eq!(
            message_from_body(body).unwrap(),
            "no content release is published"
        );
    }

    #[test]
    fn joins_the_two_fields_that_an_oauth2_endpoint_returns() {
        let body = r#"{"error": "invalid_client", "error_description": "unknown client"}"#;
        assert_eq!(
            message_from_body(body).unwrap(),
            "invalid_client: unknown client"
        );
    }

    #[test]
    fn returns_a_body_that_is_not_the_expected_json() {
        let body = "<html><body>502 Bad Gateway</body></html>";
        assert_eq!(message_from_body(body).unwrap(), body);
    }

    #[test]
    fn collapses_a_body_onto_one_line() {
        let body = "502 Bad Gateway\n\nnginx\n";
        assert_eq!(message_from_body(body).unwrap(), "502 Bad Gateway nginx");
    }

    #[test]
    fn returns_nothing_for_a_body_that_holds_no_text() {
        assert!(message_from_body("").is_none());
        assert!(message_from_body("   \n\t ").is_none());
        assert!(message_from_body(r#"{"error": "  "}"#).is_none());
    }

    #[test]
    fn a_message_holds_no_control_character() {
        let body = "{\"error\": \"bad \\u001b[2Jnote\\u202e txt\"}";
        assert_eq!(message_from_body(body).unwrap(), "bad [2Jnote txt");
        assert_eq!(printable("a\u{7}b\u{2066}c\u{85}d"), "abcd");
        assert_eq!(printable("città — ok"), "città — ok");
    }

    #[test]
    fn stops_a_long_body_at_the_limit() {
        let body = "x".repeat(MAX_MESSAGE_CHARS * 2);
        let message = message_from_body(&body).unwrap();
        assert_eq!(message.chars().count(), MAX_MESSAGE_CHARS + 3);
        assert!(message.ends_with("..."));
    }

    #[test]
    fn counts_characters_rather_than_bytes_when_it_truncates() {
        let body = "é".repeat(MAX_MESSAGE_CHARS + 10);
        let message = message_from_body(&body).unwrap();
        assert_eq!(message.chars().count(), MAX_MESSAGE_CHARS + 3);
    }

    /// A server whose `GET /content/latest` route answers with `body`.
    fn serving_latest(body: impl Into<Vec<u8>>) -> Server {
        Server::start(vec![Route::get("/content/latest", body)])
    }

    #[test]
    fn reads_a_signed_release() {
        let signer = Signer::new();
        signer.trust();
        let payload = release("25c60772", &"a".repeat(64), 1_152_003);
        let server = serving_latest(signer.envelope(&payload));
        let dir = temp_dir("remote-signed");

        let read = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap();

        let Latest::Release(read) = read else {
            panic!("the server offers a release, got {read:?}");
        };
        assert_eq!(read.hash, "25c60772");
        assert_eq!(read.sha256, "a".repeat(64));
        assert_eq!(read.size_bytes, 1_152_003);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The body of a `410 Gone` answer that carries `envelope`.
    fn gone_with(envelope: &str) -> String {
        format!(r#"{{"error":"this client is retired","removal":{envelope}}}"#)
    }

    /// The payload of a removal order for the client of the test credentials.
    fn removal_order() -> String {
        r#"{"order":"remove","client_id":"the-client-id","outbox":"keep","issued_at":1791300000}"#
            .to_string()
    }

    #[test]
    fn reads_a_removal_order_from_a_gone_answer() {
        let signer = Signer::new();
        signer.trust_for_removal();
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::get(
                "/content/latest",
                gone_with(&signer.envelope(&removal_order())),
            )
            .status(410),
        ]);
        let dir = temp_dir("remote-removal");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let read = latest_release(&config, &[]).unwrap();

        let Latest::Removal(order) = read else {
            panic!("the server sent a removal order, got {read:?}");
        };
        assert_eq!(order.outbox, removal::Outbox::Keep);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_removal_order_that_no_removal_key_signed() {
        // The key signs content and software in this thread, and no removal
        // order: a server that holds the content key cannot remove a client.
        let signer = Signer::new();
        signer.trust();
        crate::signature::trust_for_removal_in_this_test(&[]);
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::get(
                "/content/latest",
                gone_with(&signer.envelope(&removal_order())),
            )
            .status(410),
        ]);
        let dir = temp_dir("remote-removal-untrusted");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let error = latest_release(&config, &[]).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("does not obey it"), "got {text}");
        let failure = cause::of(&error);
        assert_eq!(failure.cause, Cause::Signature);
        assert_eq!(failure.status, Some(410));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_gone_answer_with_no_order_is_a_failed_check() {
        let server = Server::start(vec![
            Route::get("/content/latest", r#"{"error":"this client is retired"}"#).status(410),
        ]);
        let dir = temp_dir("remote-gone");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("the server returned HTTP 410: this client is retired"),
            "got {text}"
        );
        let failure = cause::of(&error);
        assert_eq!(failure.cause, Cause::Http);
        assert_eq!(failure.status, Some(410));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_release_that_another_key_signed() {
        // The client trusts one key, and a second one signs.
        Signer::new().trust();
        let stranger = Signer::new();
        let payload = release("25c60772", &"a".repeat(64), 1_152_003);
        let server = serving_latest(stranger.envelope(&payload));
        let dir = temp_dir("remote-stranger");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("cannot trust the content release"),
            "got {text}"
        );
        assert!(
            text.contains("no signature from a key this binary trusts"),
            "got {text}"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_release_whose_payload_was_altered() {
        let signer = Signer::new();
        signer.trust();
        let envelope: serde_json::Value = serde_json::from_str(&signer.envelope(&release(
            "25c60772",
            &"a".repeat(64),
            1_152_003,
        )))
        .unwrap();
        // A different release that carries the signature of the first one.
        let forged = serde_json::json!({
            "payload": release("25c60772", &"b".repeat(64), 1_152_003),
            "signature": envelope["signature"],
        });
        let server = serving_latest(forged.to_string());
        let dir = temp_dir("remote-altered");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("cannot trust the content release"),
            "got {text}"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_an_unsigned_release() {
        let server = serving_latest(r#"{"hash":"25c60772"}"#);
        let dir = temp_dir("remote-unsigned");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("returned no signed content release"),
            "got {text}"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_release_that_claims_too_many_bytes() {
        let signer = Signer::new();
        signer.trust();
        let payload = release("25c60772", &"a".repeat(64), MAX_ARCHIVE_BYTES + 1);
        let server = serving_latest(signer.envelope(&payload));
        let dir = temp_dir("remote-too-large");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("past the limit"), "got {text}");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_the_server_message_for_a_404() {
        let server = Server::start(vec![Route {
            status: 404,
            ..Route::get(
                "/content/latest",
                r#"{"error": "no content release is published"}"#,
            )
        }]);
        let dir = temp_dir("remote-404");

        let error = latest_release(&Config::for_test(&dir, &server.base()), &[]).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("HTTP 404"), "got {text}");
        assert!(
            text.contains("no content release is published"),
            "got {text}"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_writes_the_body_to_the_file() {
        let body: Vec<u8> = (0..1000u32).map(|n| (n % 251) as u8).collect();
        let server = Server::start(vec![Route::get("/f", body.clone())]);
        let dir = temp_dir("remote-download");
        let config = Config::for_test(&dir, &server.base());
        let dest = dir.join("f.bin");

        let written = download(&config, &format!("{}/f", server.base()), &dest, 2000).unwrap();

        assert_eq!(written, 1000);
        assert_eq!(std::fs::read(&dest).unwrap(), body);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_past_the_limit_fails_and_leaves_no_usable_file() {
        let server = Server::start(vec![Route::get("/f", vec![7u8; 1000])]);
        let dir = temp_dir("remote-download-limit");
        let config = Config::for_test(&dir, &server.base());
        let dest = dir.join("f.bin");

        let result = download(&config, &format!("{}/f", server.base()), &dest, 999);

        // The message is the subject of `a_download_past_the_limit_names_the_limit`.
        // Here the file must be gone, so that a caller that does not remove it
        // after an error leaves no oversized body behind.
        assert!(
            result.is_err(),
            "a body of 1000 bytes passed a limit of 999"
        );
        assert!(!dest.exists(), "the oversized body stayed in the file");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_past_the_limit_names_the_limit() {
        let server = Server::start(vec![Route::get("/f", vec![7u8; 1000])]);
        let dir = temp_dir("remote-download-names-limit");
        let config = Config::for_test(&dir, &server.base());
        let dest = dir.join("f.bin");

        let error = download(&config, &format!("{}/f", server.base()), &dest, 999).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("is larger than the limit of 999 bytes"),
            "got {text}"
        );
        assert!(!dest.exists(), "the oversized body stayed in the file");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_of_exactly_the_limit_succeeds() {
        let server = Server::start(vec![Route::get("/f", vec![7u8; 1000])]);
        let dir = temp_dir("remote-download-exact-limit");
        let config = Config::for_test(&dir, &server.base());
        let dest = dir.join("f.bin");

        let written = download(&config, &format!("{}/f", server.base()), &dest, 1000).unwrap();

        assert_eq!(written, 1000);
        assert_eq!(std::fs::read(&dest).unwrap(), vec![7u8; 1000]);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_empty_download_fails() {
        let server = Server::start(vec![Route::get("/f", Vec::new())]);
        let dir = temp_dir("remote-download-empty");
        let config = Config::for_test(&dir, &server.base());
        let dest = dir.join("f.bin");

        let error = download(&config, &format!("{}/f", server.base()), &dest, 2000).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("is empty"), "got {text}");
        assert!(!dest.exists(), "the empty body stayed in the file");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_past_its_limit_is_too_large() {
        let server = Server::start(vec![
            Route::get("/eleven", "0123456789a"),
            Route::get("/ten", "0123456789"),
        ]);
        let dir = temp_dir("remote-text-limit");
        let config = Config::for_test(&dir, &server.base());
        let eleven = format!("{}/eleven", server.base());
        let ten = format!("{}/ten", server.base());

        let error = fetch_text(&config, &eleven, 10).unwrap_err();
        match error {
            RemoteError::TooLarge {
                url,
                limit,
            } => {
                assert_eq!(url, eleven);
                assert_eq!(limit, 10);
            }
            other => panic!("expected TooLarge, got {other:?}"),
        }
        assert_eq!(fetch_text(&config, &ten, 10).unwrap(), "0123456789");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_compressed_download_is_measured_after_it_is_expanded() {
        // 1000 bytes of `x`, compressed with gzip to 29 bytes.
        const COMPRESSED: [u8; 29] = [
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 168, 24, 5, 163, 96, 20, 12, 119, 0, 0, 230,
            201, 65, 59, 232, 3, 0, 0,
        ];
        let server = Server::start(vec![
            Route::get("/f", COMPRESSED).header("Content-Encoding", "gzip"),
        ]);
        let dir = temp_dir("remote-download-gzip");
        let config = Config::for_test(&dir, &server.base());
        let url = format!("{}/f", server.base());
        let dest = dir.join("f.bin");

        let error = download(&config, &url, &dest, 999).unwrap_err();
        let text = chain(&error);
        assert!(
            text.contains("is larger than the limit of 999 bytes"),
            "got {text}"
        );
        assert!(!dest.exists(), "the oversized body stayed in the file");

        assert_eq!(download(&config, &url, &dest, 1000).unwrap(), 1000);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_redirect_is_followed_without_the_token() {
        // The first target is on the same host, and the second on another port.
        let elsewhere = Server::start(vec![Route::get("/elsewhere", "moved away")]);
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::get("/near", "")
                .status(302)
                .header("Location", "/here"),
            Route::get("/here", "moved"),
            Route::get("/far", "")
                .status(302)
                .header("Location", &format!("{}/elsewhere", elsewhere.base())),
        ]);
        let dir = temp_dir("remote-redirect");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let near = fetch_text(&config, &format!("{}/near", server.base()), 100).unwrap();
        let far = fetch_text(&config, &format!("{}/far", server.base()), 100).unwrap();

        assert_eq!((near.as_str(), far.as_str()), ("moved", "moved away"));
        let sent: Vec<(String, String)> = server
            .requests()
            .into_iter()
            .chain(elsewhere.requests())
            .filter(|(method, ..)| method == "GET")
            .map(|(_, path, authorization)| (path, authorization))
            .collect();
        let expected = [
            ("/near", "Bearer s"),
            ("/here", ""),
            ("/far", "Bearer s"),
            ("/elsewhere", ""),
        ]
        .map(|(path, authorization)| (path.to_string(), authorization.to_string()));
        assert_eq!(sent, expected);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_redirect_of_a_report_or_an_admin_request_is_not_followed() {
        let moved = |route: Route| route.status(302).header("Location", "/maintenance");
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            moved(Route::post("/admin", "")),
            moved(Route::put("/admin", "")),
            moved(Route::post("/report", "")),
            Route::get("/maintenance", "{}"),
        ]);
        let dir = temp_dir("remote-redirect-body");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        let admin = format!("{}/admin", server.base());

        let posted = post_admin(&config, &admin, "{}", 100);
        let put = put_admin(&config, &admin, "{}", 100);
        let report = post_report(&format!("{}/report", server.base()), "{}", None).unwrap();

        assert!(posted.is_err(), "got {posted:?}");
        assert!(put.is_err(), "got {put:?}");
        assert_eq!(report.status, 302);
        assert!(
            server
                .requests()
                .iter()
                .all(|(_, path, _)| path != "/maintenance"),
            "no redirect is followed"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_redirect_that_never_ends_fails() {
        let server = Server::start(vec![
            Route::get("/loop", "")
                .status(302)
                .header("Location", "/loop"),
        ]);
        let dir = temp_dir("remote-redirect-loop");
        let config = Config::for_test(&dir, &server.base());

        assert!(fetch_text(&config, &format!("{}/loop", server.base()), 100).is_err());
        assert_eq!(server.requests().len(), 11, "one request and 10 redirects");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
