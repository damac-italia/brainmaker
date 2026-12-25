// SPDX-License-Identifier: GPL-3.0-or-later

//! The provisioning file that you ship to an employee, and its import.
//!
//! The file is `KEY=VALUE` text. brainmaker reads it once, stores it sealed
//! under `~/.brainmaker/confidential/`, and removes the original.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::files::{FileContext, FileError};
use crate::url::{self, BaseUrlError};

/// A provisioning file, or a set of settings, that this program cannot use.
///
/// No variant holds text of the file. Any line can be a part of the client
/// secret that wrapped onto a line of its own, so an error names the line by
/// its number, and a value by its key.
#[derive(Debug, Error)]
pub enum ProvisionError {
    #[error("the provisioning file has no {KEY_API_BASE} line")]
    NoBase,
    #[error("{key} has leading or trailing whitespace")]
    Whitespace { key: &'static str },
    #[error(transparent)]
    BaseUrl(#[from] BaseUrlError),
    #[error(
        "{old} is now called {new}. Rename the key, or ask your administrator for a new brainmaker.env file."
    )]
    Renamed {
        old: &'static str,
        new: &'static str,
    },
    #[error(
        "{KEY_LEGACY_TOKEN} is no longer read. The server now issues a short-lived \
         token, so the configuration needs {}. Ask your administrator for a new \
         brainmaker.env file.",
        CREDENTIAL_KEYS.join(", ")
    )]
    LegacyToken,
    #[error(
        "the configuration has {} but not {}. Supply all three keys, or none of them.",
        present.join(", "),
        missing.join(", ")
    )]
    HalfCredential {
        present: Vec<&'static str>,
        missing: Vec<&'static str>,
    },
    /// The line has no `=`, so it assigns no value to a key.
    #[error("line {line} is not KEY=VALUE")]
    NotKeyValue { line: usize },
    #[error("line {line} has an empty key")]
    EmptyKey { line: usize },
    #[error("line {line} has an invalid key: a key holds only ASCII letters, digits, '_', and '.'")]
    InvalidKey { line: usize },
    #[error("the provisioning file holds no KEY=VALUE line")]
    Empty,
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{} is {size} bytes, larger than the limit of {MAX_BYTES} bytes", path.display())]
    TooLarge { path: PathBuf, size: u64 },
    #[error("cannot parse {}", path.display())]
    Parse {
        path: PathBuf,
        source: Box<ProvisionError>,
    },
    #[error("{} is not a usable provisioning file", path.display())]
    Unusable {
        path: PathBuf,
        source: Box<ProvisionError>,
    },
    /// `by` is the option or the variable that names the file.
    #[error("{by} names {path}, which is not a file")]
    NotAFile { by: &'static str, path: String },
}

/// Required. Base of every content and software route, with no trailing slash.
///
/// The keys carry two prefixes, because the two hosts can differ. `SWETSI_`
/// names the authorisation service that issues the token. `BRAINMAKER_` names
/// the service that serves the content and the software.
pub const KEY_API_BASE: &str = "BRAINMAKER_API_BASE";

/// Base of the `OAuth2` routes on the authorisation service.
pub const KEY_JWT_ENDPOINT: &str = "SWETSI_JWT_ENDPOINT";

/// Client identifier for the client-credentials grant.
pub const KEY_CLIENT_ID: &str = "SWETSI_CLIENT_ID";

/// Client secret for the client-credentials grant.
pub const KEY_CLIENT_SECRET: &str = "SWETSI_CLIENT_SECRET";

/// The static bearer token that earlier versions read.
///
/// The server now issues a short-lived token instead, so a file that still
/// carries this key is refused rather than silently ignored.
pub const KEY_LEGACY_TOKEN: &str = "SWETSI_TOKEN";

/// The three keys that together configure the client-credentials grant.
///
/// A file supplies all three or none of them.
pub const CREDENTIAL_KEYS: [&str; 3] = [KEY_JWT_ENDPOINT, KEY_CLIENT_ID, KEY_CLIENT_SECRET];

/// Route of the token endpoint, relative to [`KEY_JWT_ENDPOINT`].
pub const KEY_TOKEN_PATH: &str = "SWETSI_TOKEN_PATH";

/// Route that returns the latest content hash, relative to [`KEY_API_BASE`].
pub const KEY_CONTENT_LATEST_PATH: &str = "BRAINMAKER_CONTENT_LATEST_PATH";

/// Route that returns one content archive, relative to [`KEY_API_BASE`].
pub const KEY_CONTENT_ARCHIVE_PATH: &str = "BRAINMAKER_CONTENT_ARCHIVE_PATH";

/// Route that returns the signed software manifest, relative to
/// [`KEY_API_BASE`].
pub const KEY_SOFTWARE_MANIFEST_PATH: &str = "BRAINMAKER_SOFTWARE_MANIFEST_PATH";

/// Route that returns one replacement binary, relative to [`KEY_API_BASE`].
pub const KEY_SOFTWARE_BINARY_PATH: &str = "BRAINMAKER_SOFTWARE_BINARY_PATH";

/// Route that receives one note, relative to [`KEY_API_BASE`]. The note name
/// follows it as one more path segment.
pub const KEY_OUTBOX_PATH: &str = "BRAINMAKER_OUTBOX_PATH";

/// Route that names the operator of this client, relative to
/// [`KEY_API_BASE`].
pub const KEY_WHOAMI_PATH: &str = "BRAINMAKER_WHOAMI_PATH";

/// Route that receives the diagnostic report of this client, relative to
/// [`KEY_API_BASE`]. The removal report is `/removal` under it.
pub const KEY_DIAGNOSTICS_PATH: &str = "BRAINMAKER_DIAGNOSTICS_PATH";

/// Route of the notes that wait for the admin, relative to [`KEY_API_BASE`].
/// The acknowledgement is `/ack` under it. An admin copy alone reads it; a
/// laptop package never carries it.
pub const KEY_ADMIN_OUTBOX_PATH: &str = "BRAINMAKER_ADMIN_OUTBOX_PATH";

/// Route of the fleet view, relative to [`KEY_API_BASE`]. The sync log of one
/// client is `/<client_id>/syncs` under it, its diagnostics are
/// `/<client_id>/diagnostics`, and its removal is `/<client_id>/removal`. An
/// admin copy alone reads it.
pub const KEY_ADMIN_CLIENTS_PATH: &str = "BRAINMAKER_ADMIN_CLIENTS_PATH";

/// Keys that an earlier version read, each with the key that replaces it.
///
/// A configuration that still carries the old name fails, rather than falling
/// back to a default and reaching the wrong host.
pub const RENAMED_KEYS: [(&str, &str); 1] = [("SWETSI_API_BASE", KEY_API_BASE)];

/// The ten route keys, in the order the documents list them.
///
/// Each one is optional. An absent key takes the generic default in
/// [`crate::config`], so a customer who does not want their route names in a
/// public repository sets all ten.
pub const ROUTE_KEYS: [&str; 10] = [
    KEY_TOKEN_PATH,
    KEY_CONTENT_LATEST_PATH,
    KEY_CONTENT_ARCHIVE_PATH,
    KEY_SOFTWARE_MANIFEST_PATH,
    KEY_SOFTWARE_BINARY_PATH,
    KEY_OUTBOX_PATH,
    KEY_WHOAMI_PATH,
    KEY_DIAGNOSTICS_PATH,
    KEY_ADMIN_OUTBOX_PATH,
    KEY_ADMIN_CLIENTS_PATH,
];

/// Reports whether this version has a meaning for `key`.
///
/// An old name and the legacy token count as known, because each has an error
/// of its own.
fn is_known(key: &str) -> bool {
    key == KEY_API_BASE
        || key == KEY_LEGACY_TOKEN
        || CREDENTIAL_KEYS.contains(&key)
        || ROUTE_KEYS.contains(&key)
        || RENAMED_KEYS.iter().any(|(old, _)| *old == key)
}

/// Names we look for when no path is given.
///
/// Both names carry `brainmaker`. A bare `.env` is deliberately absent: running
/// brainmaker inside an unrelated project would otherwise import that project's
/// `.env` and then delete it.
const FILE_NAMES: [&str; 2] = ["brainmaker.env", ".brainmaker.env"];

/// Environment variable that names the provisioning file.
pub const CONFIG_PATH_ENV: &str = "BRAINMAKER_CONFIG";

/// Largest provisioning file we read.
const MAX_BYTES: u64 = 64 * 1024;

/// The provisioned settings.
///
/// Unknown keys are kept, so a file written for a later version survives a
/// round trip through the sealed store.
///
/// The settings hold the client secret, so their [`std::fmt::Debug`] output
/// names the keys alone.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Settings {
    values: BTreeMap<String, String>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.values.keys()).finish()
    }
}

impl Settings {
    pub fn api_base(&self) -> Option<&str> {
        self.values.get(KEY_API_BASE).map(String::as_str)
    }

    pub fn jwt_endpoint(&self) -> Option<&str> {
        self.value(KEY_JWT_ENDPOINT)
    }

    pub fn client_id(&self) -> Option<&str> {
        self.value(KEY_CLIENT_ID)
    }

    pub fn client_secret(&self) -> Option<&str> {
        self.value(KEY_CLIENT_SECRET)
    }

    /// The static token that versions before 0.2.0 read. Only the credential
    /// check reads it, and only to name the reason a stale file fails.
    pub fn legacy_token(&self) -> Option<&str> {
        self.value(KEY_LEGACY_TOKEN)
    }

    /// Any key by name. An empty value counts as absent.
    ///
    /// The route keys and the renamed-key check read this, because both work
    /// over a list of key names rather than over named fields.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.value(key)
    }

    /// Reads one key. An empty value counts as absent.
    fn value(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// Renders the settings back to `KEY=VALUE` text for the sealed store.
    ///
    /// Every key survives, including one this version does not read, so a file
    /// written for a later version round-trips through the sealed store. A
    /// value that [`parse`] would trim or unquote gets one pair of quotes, which
    /// every version strips again.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.values {
            out.push_str(key);
            out.push('=');
            let reads_back = unquote(value.trim()) == value;
            let quote = if reads_back { "" } else { "\"" };
            out.push_str(quote);
            out.push_str(value);
            out.push_str(quote);
            out.push('\n');
        }
        out
    }

    /// Fails when a required key is absent or unusable.
    pub fn validate(&self) -> Result<(), ProvisionError> {
        check_renamed_keys(|key| self.value(key).is_some())?;

        let Some(base) = self.api_base() else {
            return Err(ProvisionError::NoBase);
        };
        if base.trim() != base {
            return Err(ProvisionError::Whitespace { key: KEY_API_BASE });
        }
        url::check_base_url(KEY_API_BASE, base)?;

        if let Some(endpoint) = self.jwt_endpoint() {
            if endpoint.trim() != endpoint {
                return Err(ProvisionError::Whitespace {
                    key: KEY_JWT_ENDPOINT,
                });
            }
            url::check_base_url(KEY_JWT_ENDPOINT, endpoint)?;
        }

        check_credential_set(
            |key| self.value(key).is_some(),
            self.value(KEY_LEGACY_TOKEN),
        )
    }
}

/// Fails when a source still carries a key under its old name.
///
/// `present` reports whether one key holds a non-empty value.
pub fn check_renamed_keys(present: impl Fn(&str) -> bool) -> Result<(), ProvisionError> {
    for (old, new) in RENAMED_KEYS {
        if present(old) && !present(new) {
            return Err(ProvisionError::Renamed { old, new });
        }
    }
    Ok(())
}

/// Fails when the credential keys are half configured.
///
/// `present` reports whether one key holds a non-empty value. `legacy` holds
/// the value of [`KEY_LEGACY_TOKEN`], when a source still supplies it.
///
/// All three keys, or none of them, is usable. None of them means brainmaker
/// sends no `Authorization` header, which suits a local test server.
pub fn check_credential_set(
    present: impl Fn(&str) -> bool,
    legacy: Option<&str>,
) -> Result<(), ProvisionError> {
    let missing: Vec<&'static str> = CREDENTIAL_KEYS
        .into_iter()
        .filter(|key| !present(key))
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    if missing.len() == CREDENTIAL_KEYS.len() {
        if legacy.is_some() {
            return Err(ProvisionError::LegacyToken);
        }
        return Ok(());
    }

    Err(ProvisionError::HalfCredential {
        present: CREDENTIAL_KEYS
            .into_iter()
            .filter(|key| present(key))
            .collect(),
        missing,
    })
}

/// Parses `KEY=VALUE` text.
///
/// The parser skips blank lines and lines that start with `#`. It accepts an
/// optional `export ` prefix, and it strips one pair of matching single or
/// double quotes from a value.
pub fn parse(text: &str) -> Result<Settings, ProvisionError> {
    parse_lines(text).map(|(settings, _)| settings)
}

/// Parses as [`parse`] does, and also returns the number of each line whose
/// key this version does not know.
///
/// The numbers alone leave this function. Such a line can be the rest of a
/// client secret that wrapped, so its key can be a part of the secret.
fn parse_lines(text: &str) -> Result<(Settings, Vec<usize>), ProvisionError> {
    let mut values = BTreeMap::new();
    let mut unknown = Vec::new();

    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();

        let Some((key, value)) = line.split_once('=') else {
            return Err(ProvisionError::NotKeyValue { line: index + 1 });
        };

        let key = key.trim();
        if key.is_empty() {
            return Err(ProvisionError::EmptyKey { line: index + 1 });
        }
        if !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            return Err(ProvisionError::InvalidKey { line: index + 1 });
        }

        if !is_known(key) {
            unknown.push(index + 1);
        }
        values.insert(key.to_string(), unquote(value.trim()).to_string());
    }

    if values.is_empty() {
        return Err(ProvisionError::Empty);
    }

    Ok((Settings { values }, unknown))
}

/// Removes one pair of matching quotes.
fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

/// Reads and parses a provisioning file.
///
/// Returns the settings, and the number of each line whose key this version
/// does not know, for the warning of the import.
pub fn read(path: &Path) -> Result<(Settings, Vec<usize>), ProvisionError> {
    let size = std::fs::metadata(path).at("read", path)?.len();
    if size > MAX_BYTES {
        return Err(ProvisionError::TooLarge {
            path: path.to_path_buf(),
            size,
        });
    }

    let text = std::fs::read_to_string(path).at("read", path)?;
    let (settings, unknown) = parse_lines(&text).map_err(|source| ProvisionError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;
    settings
        .validate()
        .map_err(|source| ProvisionError::Unusable {
            path: path.to_path_buf(),
            source: Box::new(source),
        })?;
    Ok((settings, unknown))
}

/// What the search takes from outside the command line.
#[derive(Debug, Clone, Default)]
struct Surroundings {
    /// The value of [`CONFIG_PATH_ENV`], when it is set and not empty.
    named: Option<String>,
    /// The directory of the running binary.
    beside_program: Option<PathBuf>,
    /// The working directory.
    working: Option<PathBuf>,
}

#[cfg(not(test))]
fn surroundings() -> Surroundings {
    let named = std::env::var(CONFIG_PATH_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let beside_program = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let working = std::env::current_dir().ok();
    Surroundings {
        named,
        beside_program,
        working,
    }
}

/// Returns empty surroundings for unit tests.
///
/// A real provisioning file in the checkout holds a client secret, and an
/// import deletes it. Unit tests pass explicit [`Surroundings`] to [`find_in`]
/// instead of reading the environment or the working directory.
#[cfg(test)]
fn surroundings() -> Surroundings {
    Surroundings::default()
}

/// Finds a provisioning file to import.
///
/// The search order is:
///
/// 1. `explicit`, from `--config`. A missing file there is an error, not a
///    silent skip.
/// 2. `$BRAINMAKER_CONFIG`. An empty value counts as absent, and a path that
///    is not a file is an error.
/// 3. `brainmaker.env`, then `.brainmaker.env`, next to the running binary.
/// 4. `brainmaker.env`, then `.brainmaker.env`, in the working directory, but
///    only when `provisioned` is false.
///
/// The working directory is searched on the first run only. The `SessionStart`
/// hook runs `sync` inside whatever project is open, and once the settings are
/// sealed, a file of that name in a project must not be imported over them and
/// deleted. A later change of endpoint goes through steps 1 to 3.
pub fn find(explicit: Option<&Path>, provisioned: bool) -> Result<Option<PathBuf>, ProvisionError> {
    find_in(explicit, provisioned, &surroundings())
}

fn find_in(
    explicit: Option<&Path>,
    provisioned: bool,
    around: &Surroundings,
) -> Result<Option<PathBuf>, ProvisionError> {
    if let Some(path) = explicit {
        if !path.is_file() {
            return Err(ProvisionError::NotAFile {
                by: "--config",
                path: path.display().to_string(),
            });
        }
        return Ok(Some(path.to_path_buf()));
    }

    if let Some(value) = &around.named {
        let path = PathBuf::from(value);
        if !path.is_file() {
            return Err(ProvisionError::NotAFile {
                by: CONFIG_PATH_ENV,
                path: value.clone(),
            });
        }
        return Ok(Some(path));
    }

    let mut directories: Vec<&Path> = Vec::new();
    if let Some(directory) = around.beside_program.as_deref() {
        directories.push(directory);
    }
    if !provisioned
        && let Some(directory) = around.working.as_deref()
        && !directories.contains(&directory)
    {
        directories.push(directory);
    }

    for directory in directories {
        for name in FILE_NAMES {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Ok(Some(candidate));
            }
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cause::chain;
    use crate::testutil::{holds_no_part_of, temp_dir};

    #[test]
    fn parses_a_plain_file() {
        let settings = parse(
            "BRAINMAKER_API_BASE=https://api.example.test/v1/brainmaker\n\
             SWETSI_JWT_ENDPOINT=https://api.example.test/swetsi/v1/\n\
             SWETSI_CLIENT_ID=the-client-id\n\
             SWETSI_CLIENT_SECRET=abc123\n",
        )
        .unwrap();
        assert_eq!(
            settings.api_base(),
            Some("https://api.example.test/v1/brainmaker")
        );
        assert_eq!(
            settings.jwt_endpoint(),
            Some("https://api.example.test/swetsi/v1/")
        );
        assert_eq!(settings.client_id(), Some("the-client-id"));
        assert_eq!(settings.client_secret(), Some("abc123"));
        settings.validate().unwrap();
    }

    #[test]
    fn skips_comments_and_blank_lines() {
        let settings = parse(
            "# the endpoint\n\
             \n\
             BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             \n\
             # SWETSI_CLIENT_SECRET=commented-out\n",
        )
        .unwrap();
        assert_eq!(settings.api_base(), Some("https://api.example.test/v1"));
        assert_eq!(settings.client_secret(), None);
    }

    #[test]
    fn accepts_export_and_quotes() {
        let settings = parse(
            "export BRAINMAKER_API_BASE=\"https://api.example.test/v1\"\n\
             SWETSI_CLIENT_SECRET='quoted secret'\n",
        )
        .unwrap();
        assert_eq!(settings.api_base(), Some("https://api.example.test/v1"));
        assert_eq!(settings.client_secret(), Some("quoted secret"));
    }

    #[test]
    fn keeps_an_unknown_key_for_a_later_version() {
        let settings = parse(
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             SWETSI_FUTURE_SETTING=42\n",
        )
        .unwrap();
        assert!(settings.to_text().contains("SWETSI_FUTURE_SETTING=42"));
        assert_eq!(parse(&settings.to_text()).unwrap(), settings);
    }

    #[test]
    fn survives_a_round_trip_through_text() {
        let settings =
            parse("BRAINMAKER_API_BASE=https://api.example.test/v1\nSWETSI_CLIENT_SECRET=abc\n")
                .unwrap();
        assert_eq!(parse(&settings.to_text()).unwrap(), settings);
    }

    #[test]
    fn a_quoted_or_padded_value_survives_the_round_trip() {
        for value in ["'abc'", "\"abc\"", " abc ", "\"", "a\"b", "abc"] {
            let settings = parse(&format!("SWETSI_FUTURE_SETTING=\"{value}\"\n")).unwrap();
            assert_eq!(settings.get("SWETSI_FUTURE_SETTING"), Some(value));

            let text = settings.to_text();
            assert!(parse(&text).unwrap() == settings, "got {text}");
            if value == "abc" {
                assert_eq!(text, "SWETSI_FUTURE_SETTING=abc\n");
            }
        }
    }

    #[test]
    fn the_settings_debug_output_never_shows_a_value() {
        let settings = parse("SWETSI_CLIENT_ID=the-id\nSWETSI_CLIENT_SECRET=the-secret\n").unwrap();
        let shown = format!("{settings:?}");
        assert!(shown.contains(KEY_CLIENT_SECRET), "got {shown}");
        assert!(
            !shown.contains("the-id") && !shown.contains("the-secret"),
            "the debug output shows a value"
        );
    }

    #[test]
    fn an_error_for_a_wrapped_secret_names_the_line_and_holds_no_part_of_it() {
        let dir = temp_dir("provision-wrapped");
        let path = dir.join("given.env");
        // The second half of a secret that an editor or a mail program moved
        // to a line of its own: with no `=`, and as base64 with its padding.
        for wrapped in ["kX7vQp2mZr9w", "kX7v+Qp2m/Zr9w==", "kX7v/Qp2mZr9w="] {
            std::fs::write(
                &path,
                format!(
                    "# issued\nBRAINMAKER_API_BASE=https://api.example.test/v1\n\
                     SWETSI_CLIENT_SECRET=first-half\n{wrapped}\n"
                ),
            )
            .unwrap();
            let error = read(&path).unwrap_err();
            let (text, debug) = (chain(&error), format!("{error:?}"));
            assert!(text.contains("line 4 "), "got {text}");
            assert!(debug.contains("line: 4 "), "got {debug}");
            for shown in [&text, &debug] {
                holds_no_part_of(wrapped, shown);
                holds_no_part_of("first-half", shown);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_error_for_a_base_url_names_the_key_and_holds_no_part_of_the_value() {
        // A secret pasted after the wrong key, and one inside a URL.
        for key in [KEY_API_BASE, KEY_JWT_ENDPOINT] {
            for value in ["kX7vQp2mZr9w", "http://kX7v:Qp2mZr9w@x9zq.example/v1"] {
                let mut text = format!("{key}={value}\n");
                if key != KEY_API_BASE {
                    text.push_str("BRAINMAKER_API_BASE=https://api.example.test/v1\n");
                }
                let error = parse(&text).unwrap().validate().unwrap_err();
                for shown in [chain(&error), format!("{error:?}")] {
                    assert!(shown.contains(key), "got {shown}");
                    holds_no_part_of("kX7vQp2mZr9w", &shown);
                    holds_no_part_of("x9zq.example", &shown);
                }
            }
        }
    }

    #[test]
    fn rejects_a_malformed_line() {
        assert!(parse("this line has no equals sign\n").is_err());
        assert!(parse("=novalue\n").is_err());
        assert!(parse("BAD KEY=value\n").is_err());
        assert!(parse("").is_err());
        assert!(parse("# only a comment\n").is_err());
    }

    #[test]
    fn rejects_a_file_without_a_usable_api_base() {
        assert!(
            parse("SWETSI_CLIENT_SECRET=abc\n")
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            parse("BRAINMAKER_API_BASE=ftp://api.example.test\n")
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            parse("BRAINMAKER_API_BASE=api.example.test\n")
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn an_empty_client_secret_counts_as_absent() {
        let settings =
            parse("BRAINMAKER_API_BASE=https://api.example.test/v1\nSWETSI_CLIENT_SECRET=\n")
                .unwrap();
        assert_eq!(settings.client_secret(), None);
    }

    #[test]
    fn accepts_a_file_with_no_credential_key() {
        // A local test server needs no credential, so an unauthenticated
        // configuration stays usable.
        parse("BRAINMAKER_API_BASE=http://localhost:8080/v1\n")
            .unwrap()
            .validate()
            .unwrap();
    }

    #[test]
    fn rejects_a_half_configured_credential() {
        let settings = parse(
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             SWETSI_CLIENT_ID=the-client-id\n",
        )
        .unwrap();
        let error = settings.validate().unwrap_err();
        let message = format!("{error}");
        assert!(message.contains("SWETSI_CLIENT_SECRET"), "got {message}");
        assert!(message.contains("SWETSI_JWT_ENDPOINT"), "got {message}");
    }

    #[test]
    fn rejects_a_key_under_its_old_name() {
        // A silent fall-back would leave the client with no base URL, or with
        // one that names the wrong service.
        let settings = parse("SWETSI_API_BASE=https://api.example.test/v1\n").unwrap();
        let error = settings.validate().unwrap_err();
        assert!(
            format!("{error}").contains("SWETSI_API_BASE is now called BRAINMAKER_API_BASE"),
            "got {error}"
        );
    }

    #[test]
    fn the_two_prefixes_split_the_two_services() {
        // SWETSI_ names the authorisation service. BRAINMAKER_ names the
        // service that serves the content and the software.
        for key in [
            KEY_JWT_ENDPOINT,
            KEY_CLIENT_ID,
            KEY_CLIENT_SECRET,
            KEY_TOKEN_PATH,
        ] {
            assert!(key.starts_with("SWETSI_"), "got {key}");
        }
        for key in [
            KEY_API_BASE,
            KEY_CONTENT_LATEST_PATH,
            KEY_CONTENT_ARCHIVE_PATH,
            KEY_SOFTWARE_MANIFEST_PATH,
            KEY_SOFTWARE_BINARY_PATH,
            KEY_OUTBOX_PATH,
            KEY_WHOAMI_PATH,
            KEY_ADMIN_OUTBOX_PATH,
            KEY_ADMIN_CLIENTS_PATH,
        ] {
            assert!(key.starts_with("BRAINMAKER_"), "got {key}");
        }
    }

    #[test]
    fn rejects_the_legacy_token_key() {
        // A file that predates the client-credentials grant must fail loudly.
        // Silent acceptance would send no Authorization header and produce an
        // HTTP 401 that names the wrong cause.
        let settings = parse(
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             SWETSI_TOKEN=an-old-static-token\n",
        )
        .unwrap();
        let error = settings.validate().unwrap_err();
        assert!(
            format!("{error}").contains("SWETSI_TOKEN is no longer read"),
            "got {error}"
        );
    }

    #[test]
    fn rejects_a_plain_jwt_endpoint_that_leaves_this_machine() {
        // The client secret travels to this endpoint, so the TLS rule applies
        // to it as it applies to the base URL.
        let settings = parse(
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             SWETSI_JWT_ENDPOINT=http://api.example.test/swetsi/v1/\n\
             SWETSI_CLIENT_ID=the-client-id\n\
             SWETSI_CLIENT_SECRET=abc123\n",
        )
        .unwrap();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn rejects_a_plain_api_base_that_leaves_this_machine() {
        // The token travels on every request, so a plain base URL must not
        // reach the network.
        assert!(
            parse("BRAINMAKER_API_BASE=http://api.example.test/v1\n")
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            parse("BRAINMAKER_API_BASE=http://localhost:8080/v1\n")
                .unwrap()
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn no_search_name_is_a_bare_dot_env() {
        // A bare ".env" would import and then delete an unrelated project's
        // file when brainmaker runs in that project's directory.
        assert!(!FILE_NAMES.contains(&".env"));
        assert!(FILE_NAMES.iter().all(|name| name.contains("brainmaker")));
    }

    #[test]
    fn find_reads_the_working_directory_on_the_first_run_only() {
        // The hook runs inside whatever project is open. A brainmaker.env
        // there must not replace sealed settings and then be deleted.
        let dir = temp_dir("find-cwd");
        let file = dir.join("brainmaker.env");
        std::fs::write(&file, "BRAINMAKER_API_BASE=https://api.example.test\n").unwrap();

        let around = Surroundings {
            working: Some(dir.clone()),
            ..Surroundings::default()
        };
        let first = find_in(None, false, &around);
        let later = find_in(None, true, &around);

        assert_eq!(first.unwrap(), Some(file), "the first run imports the file");
        assert!(
            later.unwrap().is_none(),
            "a provisioned run leaves it alone"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn find_prefers_the_named_file_to_the_file_beside_the_program() {
        let dir = temp_dir("find-named");
        let beside = dir.join("bin");
        std::fs::create_dir_all(&beside).unwrap();
        let named = dir.join("named.env");
        std::fs::write(&named, "BRAINMAKER_API_BASE=https://api.example.test\n").unwrap();
        std::fs::write(
            beside.join("brainmaker.env"),
            "BRAINMAKER_API_BASE=https://api.example.test\n",
        )
        .unwrap();

        let around = Surroundings {
            named: Some(named.display().to_string()),
            beside_program: Some(beside),
            working: None,
        };
        let found = find_in(None, false, &around).unwrap();
        assert_eq!(found, Some(named));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn find_reads_the_directory_of_the_program_on_every_run() {
        let dir = temp_dir("find-beside");
        let file = dir.join("brainmaker.env");
        std::fs::write(&file, "BRAINMAKER_API_BASE=https://api.example.test\n").unwrap();

        let around = Surroundings {
            beside_program: Some(dir.clone()),
            ..Surroundings::default()
        };
        let found = find_in(None, true, &around).unwrap();
        assert_eq!(found, Some(file));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn find_refuses_a_named_path_that_is_no_file() {
        let dir = temp_dir("find-missing-named");
        let missing = dir.join("missing.env");
        let around = Surroundings {
            named: Some(missing.display().to_string()),
            ..Surroundings::default()
        };
        let error = find_in(None, false, &around).unwrap_err();
        assert!(matches!(
            error,
            ProvisionError::NotAFile {
                by: CONFIG_PATH_ENV,
                ..
            }
        ));
        assert!(error.to_string().contains(CONFIG_PATH_ENV));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn find_in_a_unit_test_sees_no_file_of_the_machine() {
        assert_eq!(find(None, false).unwrap(), None);
    }

    #[test]
    fn find_rejects_an_explicit_path_that_does_not_exist() {
        let missing = Path::new("/nonexistent/brainmaker.env");
        assert!(find(Some(missing), false).is_err());
    }
}
