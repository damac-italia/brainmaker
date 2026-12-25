// SPDX-License-Identifier: GPL-3.0-or-later

//! Paths, endpoint URLs, and credentials for one run.
//!
//! No endpoint is compiled into this binary. Every URL comes from the
//! provisioning file that you ship to an employee. See [`crate::provision`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::auth::{self, TokenCache};
use crate::files::FileContext;
use crate::provision::{self, Settings};
use crate::secretstore;
use crate::url;

mod credentials;
mod error;
mod layout;
mod routes;
mod urls;

pub use credentials::{CredentialError, Credentials};
pub use error::{ConfigError, InvalidHash, ValueError};
pub use layout::{Layout, LayoutError};
pub use routes::{RouteError, Routes};

/// Environment variable that overrides the provisioned base URL.
pub const API_BASE_ENV: &str = provision::KEY_API_BASE;

/// Environment variable that overrides the provisioned `OAuth2` endpoint.
pub const JWT_ENDPOINT_ENV: &str = provision::KEY_JWT_ENDPOINT;

/// Environment variable that overrides the provisioned client identifier.
pub const CLIENT_ID_ENV: &str = provision::KEY_CLIENT_ID;

/// Environment variable that overrides the provisioned client secret.
pub const CLIENT_SECRET_ENV: &str = provision::KEY_CLIENT_SECRET;

/// Length of a content hash, in characters.
pub const HASH_LEN: usize = 8;

/// Largest archive we accept from the server.
pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

/// Largest single file we extract from an archive.
pub const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;

/// Largest total payload we extract from one archive. This bounds the damage a
/// zip bomb can do to the disk.
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;

/// Largest software manifest we accept from the server.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Largest replacement binary we accept from the server.
pub const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;

/// Largest note that push sends. The server refuses a larger one.
pub const MAX_NOTE_BYTES: u64 = 64 * 1024;

/// Largest diagnostic report that this client sends. The server refuses a
/// larger one.
pub const MAX_REPORT_BYTES: u64 = 64 * 1024;

/// Where the settings for this run came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A provisioning file was found and imported during this run.
    Imported { from: PathBuf, removed: bool },
    /// The sealed store held the settings.
    Stored,
    /// The environment supplied every setting, and no store was needed.
    Environment,
}

/// Fails for a provisioning file whose values this client could not use.
///
/// `provision::read` already checked the base URLs and the credential set.
/// This adds the two checks that live in this module: the character rules on
/// the credentials, and the rules on the ten routes. It runs before the
/// store is written, so a file that fails leaves the previous store, and the
/// file itself, in place.
fn check_importable(settings: &Settings) -> Result<(), ValueError> {
    if let (Some(endpoint), Some(id), Some(secret)) = (
        settings.jwt_endpoint(),
        settings.client_id(),
        settings.client_secret(),
    ) {
        Credentials::new(endpoint, id.to_string(), secret.to_string())?;
    }
    Routes::load(|key| settings.get(key).map(str::to_string))?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Config {
    layout: Layout,
    base_url: String,
    routes: Routes,
    credentials: Option<Credentials>,
    /// The access token for this run. One `Config` owns one cache, and every
    /// clone of it shares that cache.
    tokens: Arc<TokenCache>,
    source: Source,
}

/// What `Config::load` needs from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// `--dir`, overriding `~/.brainmaker`.
    pub root: Option<PathBuf>,
    /// `--url`, overriding the provisioned base URL.
    pub base_url: Option<String>,
    /// `--config`, naming a provisioning file to import.
    pub config: Option<PathBuf>,
    /// `--keep-config`, leaving the provisioning file in place after import.
    pub keep_config: bool,
}

/// Opens the sealed store and reads the settings in it.
fn stored_settings(store: &Path) -> Result<Settings, ConfigError> {
    let sealed = std::fs::read(store).at("read", store)?;
    let plaintext = secretstore::open(&sealed).map_err(|source| ConfigError::Open {
        path: store.to_path_buf(),
        source,
    })?;
    // The error of `String::from_utf8` holds every byte that it read, and
    // these bytes hold the client secret.
    let text = std::str::from_utf8(&plaintext).map_err(ConfigError::StoreNotText)?;
    provision::parse(text).map_err(ConfigError::StoreDamaged)
}

/// Fails when the provisioning file is the store or its temporary file, also
/// through a symbolic link.
///
/// The import would write over the file before the store is proved, or delete
/// the new store in place of the file.
fn check_apart(file: &Path, store: &Path) -> Result<(), ConfigError> {
    let same = |other: &Path| match (file.canonicalize(), other.canonicalize()) {
        (Ok(file), Ok(other)) => file == other,
        _ => false,
    };
    if same(store) || same(&secretstore::temporary_path(store)) {
        return Err(ConfigError::InPlaceOfStore {
            path: file.to_path_buf(),
        });
    }
    Ok(())
}

/// Fails when the settings that the store gave back are not the ones of the
/// file. The error names the two paths, and no value.
fn check_stored(
    stored: &Settings,
    settings: &Settings,
    store: &Path,
    file: &Path,
) -> Result<(), ConfigError> {
    if stored == settings {
        return Ok(());
    }
    Err(ConfigError::StoreDiffers {
        store: store.to_path_buf(),
        file: file.to_path_buf(),
    })
}

/// Reads the settings from a provisioning file or the sealed store.
///
/// An import writes the sealed store first, and reads it back. Only a store
/// that opens and holds the same settings lets the import remove the
/// provisioning file, unless the user asked to keep it.
fn read_settings(
    options: &Options,
    store: &Path,
    log: &dyn Fn(&str),
) -> Result<(Settings, Source), ConfigError> {
    let mut source = Source::Stored;
    let mut settings = Settings::default();

    if let Some(path) = provision::find(options.config.as_deref(), store.is_file())? {
        check_apart(&path, store)?;
        let (read, unknown_lines) = provision::read(&path)?;
        settings = read;
        if let Err(source) = check_importable(&settings) {
            return Err(ConfigError::Unusable { path, source });
        }
        let sealed = secretstore::seal(settings.to_text().as_bytes())?;
        secretstore::write_owner_only(store, &sealed)?;
        // The store is about to be the only copy of the credential. An error
        // here ends the run, and the provisioning file stays.
        check_stored(&stored_settings(store)?, &settings, store, &path)?;
        log(&format!(
            "Imported the configuration from {}",
            path.display()
        ));
        // The key can be a part of the client secret, so name the line alone.
        for line in unknown_lines {
            log(&format!(
                "warning: line {line} of {} has a key that this version of brainmaker does \
                 not know. If a value wrapped onto that line, the stored value is cut short. \
                 Compare the line with the file that your administrator sent, or ask for a \
                 new one.",
                path.display()
            ));
        }
        let binding = secretstore::binding();
        if binding.is_weak() {
            log(&format!(
                "warning: this system gives no machine identifier, so the sealed settings \
                 are bound to: {}. A copy of {} opens on another machine that has the \
                 same binary.",
                binding.name(),
                store.display()
            ));
        }

        let mut removed = false;
        if options.keep_config {
            log(&format!(
                "warning: {} still holds the client secret, because --keep-config was given.",
                path.display()
            ));
        } else {
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    removed = true;
                    log(&format!("Removed {} after the import.", path.display()));
                }
                Err(error) => {
                    // The settings are stored, so the run continues. Say
                    // it plainly, because the file still holds the client
                    // secret.
                    log(&format!(
                        "warning: cannot remove {}: {error}. Delete it yourself.",
                        path.display()
                    ));
                }
            }
        }

        source = Source::Imported {
            from: path,
            removed,
        };
    } else if store.is_file() {
        settings = stored_settings(store)?;
    }

    Ok((settings, source))
}

impl Config {
    /// Loads the settings for one run.
    ///
    /// The order is:
    ///
    /// 1. Import a provisioning file when one is present, and remove it.
    /// 2. Otherwise read the sealed store.
    /// 3. Apply the environment and the command line on top.
    ///
    /// The function fails when no source supplies a base URL, because this
    /// binary carries no default endpoint.
    pub fn load(options: &Options, log: &dyn Fn(&str)) -> Result<Self, ConfigError> {
        let layout = Layout::resolve(options.root.as_deref())?;

        let store = layout.store_path();
        let (settings, mut source) = read_settings(options, &store, log)?;

        // The environment can also carry an old key name, so check the merged
        // set rather than the stored one.
        provision::check_renamed_keys(|key| {
            env_value(key).is_some() || settings.get(key).is_some()
        })?;

        // The environment and the command line override the stored values.
        let mut base_url =
            env_value(API_BASE_ENV).or_else(|| settings.api_base().map(str::to_string));
        let jwt_endpoint =
            env_value(JWT_ENDPOINT_ENV).or_else(|| settings.jwt_endpoint().map(str::to_string));
        let client_id =
            env_value(CLIENT_ID_ENV).or_else(|| settings.client_id().map(str::to_string));
        let client_secret =
            env_value(CLIENT_SECRET_ENV).or_else(|| settings.client_secret().map(str::to_string));
        let legacy_token = env_value(provision::KEY_LEGACY_TOKEN)
            .or_else(|| settings.legacy_token().map(str::to_string));

        if let Some(value) = options.base_url.clone() {
            base_url = Some(value);
        }

        if source == Source::Stored && !store.is_file() {
            if base_url.is_some() {
                source = Source::Environment;
            } else {
                return Err(ConfigError::NotProvisioned);
            }
        }

        let Some(base_url) = base_url else {
            return Err(ConfigError::NoBaseUrl);
        };

        let base_url = base_url.trim().trim_end_matches('/').to_string();
        url::check_base_url(API_BASE_ENV, &base_url)?;

        // The environment can complete a stored credential, and it can also
        // leave one half configured. Check the merged set, not the stored one.
        provision::check_credential_set(
            |key| match key {
                JWT_ENDPOINT_ENV => jwt_endpoint.is_some(),
                CLIENT_ID_ENV => client_id.is_some(),
                CLIENT_SECRET_ENV => client_secret.is_some(),
                _ => false,
            },
            legacy_token.as_deref(),
        )?;

        let credentials = match (jwt_endpoint, client_id, client_secret) {
            (Some(endpoint), Some(id), Some(secret)) => {
                Some(Credentials::new(&endpoint, id, secret).map_err(ValueError::from)?)
            }
            _ => None,
        };

        // The environment overrides one route at a time, as it does for the
        // other keys.
        let routes =
            Routes::load(|key| env_value(key).or_else(|| settings.get(key).map(str::to_string)))
                .map_err(ValueError::from)?;

        Ok(Self {
            layout,
            base_url,
            routes,
            credentials,
            tokens: Arc::new(TokenCache::default()),
            source,
        })
    }

    /// File that holds the sealed settings.
    pub fn store_path(&self) -> PathBuf {
        self.layout.store_path()
    }

    /// Where this run's settings came from.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// The root and every path under it, for the code that works without the
    /// settings, as `uninstall` does.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Root directory that holds the content, the state file, and the
    /// temporary directories.
    pub fn root(&self) -> &Path {
        self.layout.root()
    }

    /// Directory that holds the extracted content.
    pub fn content_dir(&self) -> PathBuf {
        self.layout.content_dir()
    }

    /// File that records the installed hash.
    pub fn state_file(&self) -> PathBuf {
        self.layout.state_file()
    }

    /// Directory that receives a fresh extraction before the swap.
    pub fn staging_dir(&self) -> PathBuf {
        self.layout.staging_dir()
    }

    /// Directory that holds the previous content between the swap and the
    /// delete.
    pub fn trash_dir(&self) -> PathBuf {
        self.layout.trash_dir()
    }

    /// File that receives the downloaded archive.
    pub fn download_file(&self) -> PathBuf {
        self.layout.download_file()
    }

    /// File that one run locks while it installs content.
    pub fn lock_file(&self) -> PathBuf {
        self.layout.lock_file()
    }

    /// File that one run locks while it replaces the program.
    pub fn update_lock_file(&self) -> PathBuf {
        self.layout.update_lock_file()
    }

    /// Directory where the operator's Claude writes the notes.
    pub fn outbox_dir(&self) -> PathBuf {
        self.layout.outbox_dir()
    }

    /// Directory that holds each sent note.
    pub fn sent_dir(&self) -> PathBuf {
        self.layout.sent_dir()
    }

    /// Directory that holds each note that broke a rule.
    pub fn rejected_dir(&self) -> PathBuf {
        self.layout.rejected_dir()
    }

    /// File that one run locks while it pushes notes.
    pub fn outbox_lock_file(&self) -> PathBuf {
        self.layout.outbox_lock_file()
    }

    /// File that records the last push that sent a note.
    pub fn push_state_file(&self) -> PathBuf {
        self.layout.push_state_file()
    }

    /// File that holds the operator name that the server gives this client.
    pub fn operator_file(&self) -> PathBuf {
        self.layout.operator_file()
    }

    /// File that one admin command locks while it collects notes.
    pub fn admin_lock_file(&self) -> PathBuf {
        self.layout.admin_lock_file()
    }

    /// File that holds the run log.
    pub fn run_log_file(&self) -> PathBuf {
        self.layout.run_log_file()
    }

    /// File that records the last diagnostic report.
    pub fn report_record_file(&self) -> PathBuf {
        self.layout.report_record_file()
    }

    /// File that one run locks while it sends the diagnostic report.
    pub fn report_lock_file(&self) -> PathBuf {
        self.layout.report_lock_file()
    }

    /// File that each `sync` shares until the files that `session-context`
    /// reads are current.
    pub fn session_lock_file(&self) -> PathBuf {
        self.layout.session_lock_file()
    }

    /// File that holds the removal key of the admin.
    pub fn removal_key_file(&self) -> PathBuf {
        self.layout.removal_key_file()
    }

    /// Base of every API route, without a trailing slash.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The client credentials, or `None` when the run is unauthenticated.
    pub fn credentials(&self) -> Option<&Credentials> {
        self.credentials.as_ref()
    }

    /// The access token cache for this run.
    pub fn tokens(&self) -> &TokenCache {
        &self.tokens
    }

    /// Describes the credentials without disclosing them. Never print the
    /// client identifier or the client secret.
    pub fn credentials_summary(&self) -> String {
        match self.credentials.as_ref() {
            Some(credentials) => format!(
                "client-credentials grant, scope {}, {} for the outbox, and {} for the admin \
                 commands, client id {} characters, secret {} characters",
                auth::SCOPE_SYNC,
                auth::SCOPE_OUTBOX_WRITE,
                auth::SCOPE_OUTBOX_READ,
                credentials.client_id.chars().count(),
                credentials.client_secret.chars().count()
            ),
            None => "absent".to_string(),
        }
    }

    /// The token endpoint in use, or `<none>`.
    pub fn token_url_summary(&self) -> String {
        self.token_url().unwrap_or_else(|| "<none>".to_string())
    }
}

#[cfg(not(test))]
fn env_value(key: &str) -> Option<String> {
    match std::env::var(key) {
        Ok(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
        _ => None,
    }
}

/// Rejects any hash that we must not put in a URL or in a path.
///
/// The hash reaches us from the network, and we interpolate it into both a URL
/// and a file name. We therefore accept 8 ASCII alphanumeric characters and
/// nothing else. That excludes `/`, `.`, `..`, `%`, and `?`.
pub fn validate_hash(hash: &str) -> Result<(), InvalidHash> {
    if hash.chars().count() != HASH_LEN || !hash.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(InvalidHash {
            hash: hash.to_string(),
        });
    }
    Ok(())
}

// This block follows every production item on purpose. The test
// `no_endpoint_is_compiled_into_this_module` reads only the text that comes
// before the first item that is built for tests alone, so a block placed
// earlier would take the rest of the file out of that check.
#[cfg(test)]
impl Config {
    /// A configuration for a test: the root, a base URL, and nothing else.
    pub fn for_test(root: &Path, base_url: &str) -> Self {
        Self {
            layout: Layout {
                root: root.to_path_buf(),
            },
            base_url: base_url.to_string(),
            routes: Routes::default(),
            credentials: None,
            tokens: Arc::new(TokenCache::default()),
            source: Source::Stored,
        }
    }

    /// The same, with client credentials for a token endpoint.
    pub fn for_test_with_credentials(root: &Path, base_url: &str, jwt_endpoint: &str) -> Self {
        let mut config = Self::for_test(root, base_url);
        config.credentials = Some(
            Credentials::new(
                jwt_endpoint,
                "the-client-id".to_string(),
                "the-client-secret".to_string(),
            )
            .expect("the test credentials are usable"),
        );
        config
    }
}

/// Returns [`None`] so unit tests never read environment variables of the
/// developer's shell, such as a client secret. `tests/command_line.rs` covers
/// the real environment with the real binary.
#[cfg(test)]
fn env_value(_key: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod fixtures;

#[cfg(test)]
mod tests {
    use super::fixtures::{config_for, credentials_for};
    use super::*;
    use crate::cause::chain;
    use crate::testutil::holds_no_part_of;

    #[test]
    fn accepts_an_eight_character_alphanumeric_hash() {
        assert!(validate_hash("a1b2c3d4").is_ok());
        assert!(validate_hash("DEADBEEF").is_ok());
    }

    #[test]
    fn rejects_a_hash_of_the_wrong_length() {
        assert!(validate_hash("a1b2c3d").is_err());
        assert!(validate_hash("a1b2c3d4e").is_err());
        assert!(validate_hash("").is_err());
    }

    #[test]
    fn rejects_a_hash_that_can_escape_a_path_or_a_url() {
        assert!(validate_hash("../../etc").is_err());
        assert!(validate_hash("a1b2c3d/").is_err());
        assert!(validate_hash("a1b2%2e2e").is_err());
        assert!(validate_hash("a1b2c3d.").is_err());
    }

    #[test]
    fn the_store_lives_under_confidential() {
        let config = config_for("https://api.example.test/v1");
        assert!(config.store_path().ends_with("confidential/config.enc"));
    }

    #[test]
    fn the_credentials_summary_never_shows_the_secret() {
        let mut config = config_for("https://api.example.test/v1");
        assert_eq!(config.credentials_summary(), "absent");

        config.credentials = Some(credentials_for("https://api.example.test/swetsi/v1/"));
        let summary = config.credentials_summary();
        assert!(!summary.contains("super-secret-value"), "got {summary}");
        assert!(!summary.contains("the-client-id"), "got {summary}");
        assert!(summary.contains("secret 18 characters"), "got {summary}");
    }

    /// The client secret in the test files. No error text may show it.
    const TEST_SECRET: &str = "s3cr3t-value-7f3a";

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brainmaker-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The settings of a provisioning file that holds a base URL, the three
    /// credential keys, and one route.
    fn file_settings(client_id: &str, latest_path: &str) -> Settings {
        provision::parse(&format!(
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             SWETSI_JWT_ENDPOINT=https://api.example.test/swetsi/v1/\n\
             SWETSI_CLIENT_ID={client_id}\n\
             SWETSI_CLIENT_SECRET={TEST_SECRET}\n\
             BRAINMAKER_CONTENT_LATEST_PATH={latest_path}\n"
        ))
        .unwrap()
    }

    #[test]
    fn accepts_a_file_whose_routes_and_credentials_are_usable() {
        let settings = file_settings("the-client-id", "state/current");
        let result = check_importable(&settings);
        assert!(result.is_ok(), "got {result:?}");
    }

    #[test]
    fn refuses_a_file_whose_route_is_a_whole_url() {
        let settings = file_settings("the-client-id", "https://other.example.test/x");
        assert!(check_importable(&settings).is_err());
    }

    #[test]
    fn refuses_a_file_whose_route_climbs_out_of_the_base() {
        let settings = file_settings("the-client-id", "../x");
        assert!(check_importable(&settings).is_err());
    }

    #[test]
    fn refuses_a_file_whose_client_id_holds_a_colon() {
        let settings = file_settings("a:b", "state/current");
        let error = check_importable(&settings).unwrap_err();
        let shown = chain(&error);
        // The error must name the identifier key and must not show the secret.
        // The failure messages leave out the error text, so that a failing run
        // does not print the secret either.
        assert!(
            shown.contains(CLIENT_ID_ENV),
            "the error does not name {CLIENT_ID_ENV}"
        );
        assert!(
            !shown.contains(TEST_SECRET),
            "the error text shows the client secret"
        );
    }

    #[test]
    fn a_file_that_fails_the_check_leaves_the_store_and_itself_in_place() {
        let dir = temp_dir("import-bad-route");
        let file = dir.join("bad.env");
        std::fs::write(
            &file,
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             BRAINMAKER_CONTENT_LATEST_PATH=../x\n",
        )
        .unwrap();

        let options = Options {
            root: Some(dir.join("root")),
            base_url: None,
            config: Some(file.clone()),
            keep_config: false,
        };
        let result = Config::load(&options, &|_: &str| {});

        assert!(result.is_err(), "the route leaves the base URL");
        assert!(file.exists(), "the failed import removed the file");
        assert!(
            !dir.join("root/confidential/config.enc").exists(),
            "the failed import wrote the store"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// A file with a base URL and a whole credential, whose last line is line 5.
    const USABLE: &str = "# issued\n\
         BRAINMAKER_API_BASE=https://api.example.test/v1\n\
         SWETSI_JWT_ENDPOINT=https://api.example.test/swetsi/v1/\n\
         SWETSI_CLIENT_ID=the-client-id\n\
         SWETSI_CLIENT_SECRET=hT5xLq8dVn3b\n";

    /// Imports a file that holds `text`, and then loads the sealed store.
    ///
    /// Returns the path of the file, what each of the two runs logged, and the
    /// text in the store.
    fn import_then_load(text: &str) -> (String, Vec<String>, Vec<String>, String) {
        let dir = crate::testutil::temp_dir("import-unknown-key");
        let file = dir.join("given.env");
        std::fs::write(&file, text).unwrap();
        let mut options = Options {
            root: Some(dir.join("root")),
            config: Some(file.clone()),
            ..Options::default()
        };
        let load = |options: &Options| {
            let lines = std::cell::RefCell::new(Vec::new());
            let log = |line: &str| lines.borrow_mut().push(line.to_string());
            let config = Config::load(options, &log).unwrap();
            let store = stored_settings(&config.layout.store_path()).unwrap();
            (lines.into_inner(), store.to_text())
        };

        let (imported, stored) = load(&options);
        assert!(!file.exists(), "the import leaves the file");
        options.config = None;
        let (loaded, stored_again) = load(&options);
        assert!(stored == stored_again, "the second run changes the store");

        std::fs::remove_dir_all(&dir).unwrap();
        (file.display().to_string(), imported, loaded, stored)
    }

    /// The lines that warn about an unknown key.
    fn unknown_key_warnings(log: &[String]) -> Vec<&String> {
        log.iter()
            .filter(|line| line.contains("does not know"))
            .collect()
    }

    #[test]
    fn an_import_warns_about_a_wrapped_secret_and_shows_no_part_of_it() {
        for wrapped in ["kX7vQp2mZr9w=", "kX7vQp2mZr9w==", "kX7v.Qp2m_Zr9w=x8Jt"] {
            let (path, imported, loaded, stored) =
                import_then_load(&format!("{USABLE}{wrapped}\n"));

            let warnings = unknown_key_warnings(&imported);
            assert_eq!(warnings.len(), 1, "got {imported:?}");
            assert!(
                warnings[0].starts_with(&format!("warning: line 6 of {path} ")),
                "got {imported:?}"
            );
            let position = |start: &str| imported.iter().position(|line| line.starts_with(start));
            assert!(
                position("warning: line 6 ").unwrap() < position("Removed ").unwrap(),
                "got {imported:?}"
            );
            assert!(stored.contains(wrapped), "the store lost the unknown key");
            assert!(loaded.is_empty(), "got {loaded:?}");
            for shown in &imported {
                holds_no_part_of(wrapped, shown);
                holds_no_part_of("hT5xLq8dVn3b", shown);
            }
        }
    }

    #[test]
    fn an_import_keeps_a_quoted_value_and_opens_again() {
        let text = USABLE.replace("hT5xLq8dVn3b", "\"'hT5xLq8dVn3b'\"");
        let (_, imported, loaded, stored) = import_then_load(&text);

        // The failure message leaves out the store, which holds the secret.
        assert!(
            stored.contains("SWETSI_CLIENT_SECRET=\"'hT5xLq8dVn3b'\"\n"),
            "the store changes the quoted secret"
        );
        assert!(loaded.is_empty(), "got {loaded:?}");
        for shown in &imported {
            holds_no_part_of("'hT5xLq8dVn3b'", shown);
        }
    }

    #[test]
    fn a_store_that_differs_from_the_file_is_an_error_without_a_value() {
        let (store, file) = (Path::new("config.enc"), Path::new("given.env"));
        let settings = file_settings("the-client-id", "state/current");
        assert!(check_stored(&settings.clone(), &settings, store, file).is_ok());

        let other = file_settings("another-id", "state/current");
        let error = check_stored(&other, &settings, store, file).unwrap_err();
        assert_eq!(
            chain(&error),
            "the settings in config.enc do not match given.env after the import, \
             so the file stays"
        );
        for shown in [chain(&error), format!("{error:?}")] {
            for value in [TEST_SECRET, "the-client-id", "another-id"] {
                holds_no_part_of(value, &shown);
            }
        }
    }

    #[test]
    fn an_import_refuses_a_file_in_the_place_of_the_store() {
        let dir = crate::testutil::temp_dir("import-in-place");
        let confidential = dir.join("root").join("confidential");
        std::fs::create_dir_all(&confidential).unwrap();
        for name in ["config.enc", "config.tmp"] {
            let file = confidential.join(name);
            std::fs::write(&file, USABLE).unwrap();
            let options = Options {
                root: Some(dir.join("root")),
                config: Some(file.clone()),
                ..Options::default()
            };

            let error = Config::load(&options, &|_: &str| {}).unwrap_err();

            assert!(
                matches!(&error, ConfigError::InPlaceOfStore { path } if *path == file),
                "got {}",
                chain(&error)
            );
            assert!(
                std::fs::read_to_string(&file).unwrap() == USABLE,
                "the refused import changed {name}"
            );
            std::fs::remove_file(&file).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_import_warns_about_each_line_with_an_unknown_key() {
        // Lines 6, 8 and 9. The last two have the same key.
        let (path, imported, loaded, _) = import_then_load(&format!(
            "{USABLE}kX7vQp2mZr9w=\n\nexport hB4nWc6y=\nhB4nWc6y=\n"
        ));
        let warnings = unknown_key_warnings(&imported);
        assert_eq!(warnings.len(), 3, "got {imported:?}");
        for (warning, line) in warnings.iter().zip([6, 8, 9]) {
            assert!(
                warning.starts_with(&format!("warning: line {line} of {path} ")),
                "got {imported:?}"
            );
        }
        for shown in &imported {
            holds_no_part_of("kX7vQp2mZr9w=", shown);
            holds_no_part_of("hB4nWc6y=", shown);
        }
        assert!(loaded.is_empty(), "got {loaded:?}");
    }

    #[test]
    fn an_import_does_not_warn_about_a_key_that_this_version_knows() {
        let mut text = format!("{USABLE}\n# the routes\n");
        for key in provision::ROUTE_KEYS {
            text.push_str(&[key, "=a/b\n# kX7vQp2mZr9w=\n"].concat());
        }
        // Beside their replacements, the keys of earlier versions pass.
        text.push_str("SWETSI_API_BASE=x\nSWETSI_TOKEN=x\n");
        let (_, imported, loaded, _) = import_then_load(&text);
        assert!(
            unknown_key_warnings(&imported).is_empty(),
            "got {imported:?}"
        );
        assert!(loaded.is_empty(), "got {loaded:?}");
    }

    #[test]
    fn a_store_that_is_not_text_reaches_no_error() {
        let dir = temp_dir("store-not-text");
        let layout = Layout::resolve(Some(&dir.join("root"))).unwrap();
        let sealed = secretstore::seal(b"SWETSI_CLIENT_SECRET=the-secret\xff\n").unwrap();
        secretstore::write_owner_only(&layout.store_path(), &sealed).unwrap();

        let error = stored_settings(&layout.store_path()).unwrap_err();

        assert!(
            chain(&error).starts_with("the stored configuration is not valid UTF-8: "),
            "got {}",
            chain(&error)
        );
        // Debug prints bytes as numbers: 116, 104, 101 is "the".
        assert!(
            !format!("{error:?}").contains("116, 104, 101"),
            "the error holds the store"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_bad_file_leaves_a_working_store_as_it_was() {
        let dir = temp_dir("import-keeps-store");
        let store = dir.join("root/confidential/config.enc");

        // A usable file makes the store.
        let good = dir.join("good.env");
        std::fs::write(&good, "BRAINMAKER_API_BASE=https://api.example.test/v1\n").unwrap();
        let mut options = Options {
            root: Some(dir.join("root")),
            base_url: None,
            config: Some(good),
            keep_config: false,
        };
        let loaded = Config::load(&options, &|_: &str| {});
        assert!(loaded.is_ok(), "got {loaded:?}");
        let before = std::fs::read(&store).unwrap();

        // A file with a route that leaves the base URL must not replace it.
        let bad = dir.join("bad.env");
        std::fs::write(
            &bad,
            "BRAINMAKER_API_BASE=https://api.example.test/v1\n\
             BRAINMAKER_CONTENT_LATEST_PATH=../x\n",
        )
        .unwrap();
        options.config = Some(bad.clone());
        let result = Config::load(&options, &|_: &str| {});

        assert!(result.is_err(), "the route leaves the base URL");
        assert!(bad.exists(), "the failed import removed the file");
        assert!(
            std::fs::read(&store).unwrap() == before,
            "the failed import changed the store"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_endpoint_is_compiled_into_this_module() {
        // The distributed binary must disclose no customer endpoint. This test
        // fails if someone reintroduces a compiled-in default.
        //
        // Each file holds every production item before its first item that is
        // built for tests alone.
        let files = [
            ("config.rs", include_str!("config.rs"), "fn validate_hash"),
            (
                "config/error.rs",
                include_str!("config/error.rs"),
                "struct InvalidHash",
            ),
            (
                "config/credentials.rs",
                include_str!("config/credentials.rs"),
                "fn check_credential_value",
            ),
            (
                "config/layout.rs",
                include_str!("config/layout.rs"),
                "fn absolute",
            ),
            (
                "config/routes.rs",
                include_str!("config/routes.rs"),
                "fn join",
            ),
            (
                "config/urls.rs",
                include_str!("config/urls.rs"),
                "fn token_url",
            ),
        ];
        for (name, source, last_item) in files {
            let production = source
                .split("#[cfg(test)]")
                .next()
                .expect("the file has a non-test section");
            assert!(
                production.contains(last_item),
                "the check of {name} stops before its last item"
            );
            names_no_host(name, production);
        }
    }

    /// Fails when `production`, the code of the file `name`, holds a URL with
    /// a host.
    fn names_no_host(name: &str, production: &str) {
        // A bare "https://" inside an error message is fine. A scheme followed
        // by a host character is an endpoint, and must not be here.
        for scheme in ["https://", "http://"] {
            for (index, _) in production.match_indices(scheme) {
                let next = production[index + scheme.len()..].chars().next();
                assert!(
                    !next.is_some_and(|c| c.is_ascii_alphanumeric()),
                    "{name} must hold no URL with a host outside its tests"
                );
            }
        }

        assert!(
            !production.contains("DEFAULT_BASE_URL"),
            "{name} must not reintroduce a default base URL"
        );
    }
}
