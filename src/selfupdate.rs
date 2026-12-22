// SPDX-License-Identifier: GPL-3.0-or-later

//! Replacement of the running binary from the software API.
//!
//! # Trust model
//!
//! An Ed25519 signature over the manifest is the trust anchor. The holder of
//! the signing key decides what this binary installs. The API host, the CDN in
//! front of it, and the storage bucket behind it are not trusted: a manifest
//! they alter fails its signature check before anything parses it. See
//! [`crate::signature`].
//!
//! The SHA-256 inside the signed manifest then carries that trust to the
//! binary, because an attacker who cannot forge the manifest cannot choose the
//! checksum either.
//!
//! Two further rules narrow the exposure. The manifest carries no URL at all:
//! [`crate::config::Config::binary_url`] derives the download address from the
//! base URL in the provisioning file, so a manifest cannot move the download to
//! another host, and a published manifest discloses no endpoint. And
//! [`version::is_newer`] installs only a strictly newer version, so a replayed
//! older manifest installs nothing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

use crate::config::{Config, MAX_BINARY_BYTES, MAX_MANIFEST_BYTES};
use crate::digest::DigestError;
use crate::files::{FileContext, FileError};
use crate::link::LinkError;
use crate::remote::{self, RemoteError};
use crate::signature::{self, SignatureError};
use crate::version;

/// A software check or an update that failed.
#[derive(Debug, Error)]
pub enum UpdateError {
    #[error(transparent)]
    Remote(#[from] RemoteError),
    #[error(
        "{url} did not return the expected JSON object \
         {{\"payload\": \"...\", \"signature\": \"...\"}}"
    )]
    Envelope {
        url: String,
        source: serde_json::Error,
    },
    #[error("cannot trust the software manifest from {url}")]
    Untrusted { url: String, source: SignatureError },
    #[error(
        "{url} carries a signed payload that is not the expected JSON object \
         {{\"version\": \"...\", \"platforms\": {{...}}}}"
    )]
    Manifest {
        url: String,
        source: serde_json::Error,
    },
    #[error("{url} returned the invalid version string {version:?}")]
    InvalidVersion { url: String, version: String },
    #[error(
        "--force cannot reinstall {version}, \
         because the manifest has no build for {platform}"
    )]
    NoBuildToReinstall { version: String, platform: String },
    #[error(
        "version {version} is published, but the manifest has no build for {platform}; \
         it offers {}",
        offered.join(", ")
    )]
    NoBuild {
        version: String,
        platform: String,
        offered: Vec<String>,
    },
    #[error(transparent)]
    Digest(#[from] DigestError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error(
        "another brainmaker run is replacing the program under {}; \
         run the command again when it ends",
        root.display()
    )]
    Busy { root: PathBuf },
    #[error("cannot locate the running executable")]
    NoExecutable(#[source] std::io::Error),
    #[error("the executable path has no parent directory")]
    NoParent,
    #[error(
        "cannot write in {}: {error}. Reinstall brainmaker in a directory you own, \
         or run the update with an account that can write {}",
        directory.display(),
        program.display()
    )]
    NotWritable {
        directory: PathBuf,
        program: PathBuf,
        /// In the middle of the text, so it is not the source, which prints
        /// at the end.
        error: std::io::Error,
    },
    #[cfg(unix)]
    #[error("cannot make {} executable", path.display())]
    NotExecutable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "cannot run {} --version; the download may be built for another platform",
        path.display()
    )]
    DoesNotRun {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{} --version exited with {status}", path.display())]
    Exited {
        path: PathBuf,
        status: std::process::ExitStatus,
    },
    #[error("the manifest says version {expected}, but the download reports {reported:?}")]
    OtherVersion { expected: String, reported: String },
    #[error(transparent)]
    Copy(#[from] LinkError),
}

/// Version of this binary.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// One platform's build in the manifest.
///
/// The struct carries no URL. The client derives the download address from its
/// own base URL, so a manifest that a release publishes names no host.
#[derive(Debug, Clone, Deserialize)]
pub struct Build {
    pub sha256: String,
}

/// Body of `GET {base}/software/brainmaker`.
///
/// The manifest travels as a string, and the signature covers exactly those
/// bytes. The client checks the bytes before it parses them, so key order,
/// whitespace, and escaping in the manifest change nothing: no JSON
/// canonicalisation rule takes part in the security argument.
#[derive(Debug, Clone, Deserialize)]
pub struct Envelope {
    /// The manifest, as the signer wrote it.
    pub payload: String,
    /// The Ed25519 signature over `payload`, as 128 hexadecimal characters.
    pub signature: String,
}

/// The signed payload inside an [`Envelope`].
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub platforms: BTreeMap<String, Build>,
}

/// Result of a version check.
#[derive(Debug, Clone)]
pub enum Check {
    /// The running binary is the newest one the server offers. `build` carries
    /// the published build for this platform when the manifest has one, so
    /// that `--force` can reinstall the same version.
    UpToDate {
        version: String,
        platform: String,
        build: Option<Build>,
    },
    /// The server offers a newer binary for this platform.
    Newer {
        latest: String,
        platform: String,
        build: Build,
    },
    /// The server offers a newer version, but not for this platform.
    NewerElsewhere {
        latest: String,
        platform: String,
        offered: Vec<String>,
    },
}

/// Returns the manifest key for the platform this binary runs on.
///
/// The key is `<os>-<arch>`, for example `darwin-arm64`.
pub fn platform_key() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// Reads the manifest, checks its signature, and compares its version against
/// [`CURRENT_VERSION`].
///
/// The signature check runs before the manifest is parsed, so an untrusted
/// manifest never reaches the version logic or the platform lookup.
pub fn check(config: &Config) -> Result<Check, UpdateError> {
    let url = config.software_url();
    let body = remote::fetch_text(config, &url, MAX_MANIFEST_BYTES)?;

    let envelope: Envelope = match serde_json::from_str(&body) {
        Ok(envelope) => envelope,
        Err(source) => return Err(UpdateError::Envelope { url, source }),
    };

    if let Err(source) = signature::verify(envelope.payload.as_bytes(), &envelope.signature) {
        return Err(UpdateError::Untrusted { url, source });
    }

    let manifest: Manifest = match serde_json::from_str(&envelope.payload) {
        Ok(manifest) => manifest,
        Err(source) => return Err(UpdateError::Manifest { url, source }),
    };

    if !version::validate(&manifest.version) {
        return Err(UpdateError::InvalidVersion {
            url,
            version: manifest.version,
        });
    }

    let platform = platform_key();

    if !version::is_newer(&manifest.version, CURRENT_VERSION) {
        return Ok(Check::UpToDate {
            build: manifest.platforms.get(&platform).cloned(),
            version: manifest.version,
            platform,
        });
    }

    match manifest.platforms.get(&platform) {
        Some(build) => Ok(Check::Newer {
            latest: manifest.version,
            platform,
            build: build.clone(),
        }),
        None => Ok(Check::NewerElsewhere {
            latest: manifest.version,
            platform,
            offered: manifest.platforms.keys().cloned().collect(),
        }),
    }
}

impl Build {
    /// Rejects a checksum that is not 64 hexadecimal characters.
    fn checksum(&self) -> Result<String, DigestError> {
        crate::digest::checked_sha256(&self.sha256, "the manifest")
    }
}

/// How long a run waits for another run to finish replacing the program.
///
/// The download of a binary is the long step, so this matches the wait of the
/// content install.
#[cfg(not(test))]
const UPDATE_LOCK_WAIT: Duration = Duration::from_secs(30);

/// The same wait in a test build, where a test holds the lock on purpose and
/// waits for all of it.
#[cfg(test)]
const UPDATE_LOCK_WAIT: Duration = Duration::from_secs(1);

/// Downloads `build` and puts it in place of the running binary.
///
/// The function verifies the SHA-256 and runs the new binary with `--version`
/// before it swaps. Returns the path it replaced. An update that fails leaves
/// the previous program in place. When a failed swap on Windows cannot put it
/// back, it stays beside that path as `.brainmaker-old.exe`.
///
/// The function holds the update lock until it returns, so two runs never
/// replace the program at once. It waits up to `UPDATE_LOCK_WAIT` for that
/// lock, and returns an error when another run still holds it.
///
/// When `link` has installed a copy under the root and the running binary is
/// another file, that copy is replaced too. The hook runs the copy, and an
/// update that reached only the file the user happened to run would leave
/// every session on the old version.
pub fn apply(
    config: &Config,
    latest: &str,
    build: &Build,
    log: &dyn Fn(&str),
) -> Result<PathBuf, UpdateError> {
    apply_to(&current_exe()?, config, latest, build, log)
}

/// [`apply`] for the program at `exe`. A test names a file of its own here,
/// because the running program is the test binary.
fn apply_to(
    exe: &Path,
    config: &Config,
    latest: &str,
    build: &Build,
    log: &dyn Fn(&str),
) -> Result<PathBuf, UpdateError> {
    let expected_sum = build.checksum()?;

    // One update at a time. Two runs would each remove the other's backup.
    let Some(_lock) = crate::lock::acquire(&config.update_lock_file(), UPDATE_LOCK_WAIT)? else {
        return Err(UpdateError::Busy {
            root: config.root().to_path_buf(),
        });
    };

    let url = config.binary_url(latest, &platform_key());

    let directory = exe.parent().ok_or(UpdateError::NoParent)?;

    // The staged file must sit on the same filesystem as the executable,
    // because the swap is a rename. It also needs the platform's executable
    // suffix, because `verify_runs` runs it, and Windows runs only a file
    // named `.exe`. EXE_SUFFIX is empty on Unix.
    let suffix = std::env::consts::EXE_SUFFIX;
    let staged = directory.join(format!(".brainmaker-update-{}{suffix}", std::process::id()));
    let backup = directory.join(format!(".brainmaker-old{suffix}"));

    // Safe only because the update lock is held: no other run has a staged
    // file in this directory, so every file of this kind is stale.
    remove_leftovers(directory);
    check_writable(directory, exe)?;

    let result = (|| -> Result<(), UpdateError> {
        log(&format!("Downloading {url}"));
        let bytes = remote::download(config, &url, &staged, MAX_BINARY_BYTES)?;
        log(&format!("Downloaded {bytes} bytes."));

        let actual_sum = crate::digest::sha256_of(&staged)?;
        crate::digest::check_matches(&actual_sum, &expected_sum, "the manifest")?;
        log("The SHA-256 matches the manifest.");

        #[cfg(unix)]
        set_executable(&staged)?;
        verify_runs(&staged, latest)?;
        log(&format!("The new binary reports version {latest}."));

        swap(exe, &staged, &backup)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    drop_backup(exe, &backup);
    result?;

    let installed = crate::link::installed_program(config.root());
    if installed.is_file() && !crate::link::same_file(exe, &installed) {
        replace_installed_copy(exe, &installed, log)?;
    }

    Ok(exe.to_path_buf())
}

/// Puts a copy of `exe` at `installed`, and reports it.
fn replace_installed_copy(
    exe: &Path,
    installed: &Path,
    log: &dyn Fn(&str),
) -> Result<(), UpdateError> {
    crate::link::copy_program(exe, installed)?;
    log(&format!(
        "Replaced {} too, which the SessionStart hook runs.",
        installed.display()
    ));
    Ok(())
}

/// Replaces an older copy under the root with the running program.
///
/// An update can replace the program and then fail on the copy, and a person can
/// start a newer download by hand. The hook runs the copy, so it would stay on the
/// old version, and every later check says that nothing newer is published.
///
/// `build` is this platform's build in the signed manifest. The function installs
/// the running program only when it has that checksum, and never over a newer copy.
/// It creates no copy where none exists, because `link` alone does that.
///
/// Returns true when the copy was replaced.
pub fn repair_installed_copy(
    config: &Config,
    build: &Build,
    log: &dyn Fn(&str),
) -> Result<bool, UpdateError> {
    repair_copy_from(&current_exe()?, config, build, log)
}

/// [`repair_installed_copy`] for the program at `exe`, which a test names itself.
fn repair_copy_from(
    exe: &Path,
    config: &Config,
    build: &Build,
    log: &dyn Fn(&str),
) -> Result<bool, UpdateError> {
    let installed = crate::link::installed_program(config.root());
    // The hourly agent runs the copy itself, so it stops here at no cost.
    if !installed.is_file() || crate::link::same_file(exe, &installed) {
        return Ok(false);
    }

    let published = build.checksum()?;
    if !copy_needs_repair(exe, &installed, &published)? {
        return Ok(false);
    }

    let Some(_lock) = crate::lock::acquire(&config.update_lock_file(), UPDATE_LOCK_WAIT)? else {
        return Err(UpdateError::Busy {
            root: config.root().to_path_buf(),
        });
    };
    // The run that held the lock can have replaced either file, even with a
    // version that is newer than this program.
    if !copy_needs_repair(exe, &installed, &published)? {
        return Ok(false);
    }

    replace_installed_copy(exe, &installed, log)?;
    Ok(true)
}

/// True when `exe` is the published build, and `installed` is neither that build
/// nor a newer version.
///
/// The version of `exe` proves nothing: a development build carries the number of
/// the last release, but it cannot open the sealed settings. A copy that does not
/// run, or that prints anything but its version line, counts as damaged.
fn copy_needs_repair(exe: &Path, installed: &Path, published: &str) -> Result<bool, UpdateError> {
    if crate::digest::sha256_of(installed)? == published
        || crate::digest::sha256_of(exe)? != published
    {
        return Ok(false);
    }

    let newer = version_line(installed).is_ok_and(|line| {
        line.strip_prefix("brainmaker ")
            .is_some_and(|copy| version::validate(copy) && version::is_newer(copy, CURRENT_VERSION))
    });
    Ok(!newer)
}

/// The command that installs the update, as the reader can type it.
///
/// A bare `brainmaker self-update` fails after the archive is deleted: nothing
/// puts the binary on `PATH`. So the hint names the running binary's own path.
pub fn self_update_command() -> String {
    match std::env::current_exe() {
        Ok(exe) => format!("{} self-update", exe.display()),
        Err(_) => "brainmaker self-update".to_string(),
    }
}

/// Puts `staged` at `exe`.
///
/// One rename replaces the program, so a run that is killed or that fails here
/// leaves either the old program at `exe` or the new one, and never none. A
/// running process keeps its open image, so this is safe while brainmaker
/// itself runs. Only the version for other systems writes a backup.
#[cfg(unix)]
fn swap(exe: &Path, staged: &Path, _backup: &Path) -> Result<(), FileError> {
    fs::rename(staged, exe).between("move", staged, exe)
}

/// Puts `staged` at `exe`.
///
/// Windows cannot rename a file over a running program, but it can rename the
/// running program away. So the function moves the current binary to `backup`
/// first. If the second rename fails, the function restores the old binary.
#[cfg(not(unix))]
fn swap(exe: &Path, staged: &Path, backup: &Path) -> Result<(), FileError> {
    drop_backup(exe, backup);

    fs::rename(exe, backup).between("move", exe, backup)?;

    if let Err(error) = fs::rename(staged, exe) {
        let _ = fs::rename(backup, exe);
        return Err(error).between("move", staged, exe);
    }

    Ok(())
}

/// Removes the previous program, unless it is the only one left: a swap can
/// fail, and its restore can fail too.
fn drop_backup(exe: &Path, backup: &Path) {
    if exe.exists() {
        let _ = fs::remove_file(backup);
    }
}

/// Resolves the path of the running binary, and follows symbolic links.
fn current_exe() -> Result<PathBuf, UpdateError> {
    let exe = std::env::current_exe().map_err(UpdateError::NoExecutable)?;
    // Follow a symbolic link, so that the swap replaces the real file rather
    // than the link.
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

/// Prefixes of the files that one update writes beside the program and
/// removes before it ends.
const LEFTOVER_PREFIXES: [&str; 2] = [".brainmaker-update-", ".brainmaker-probe-"];

/// Removes the files that a stopped update left in `directory`.
///
/// An update that is killed never reaches its own cleanup, and its staged
/// download can be as large as the program. The caller holds the update
/// lock, so no other update is running, and every such file is stale.
fn remove_leftovers(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if LEFTOVER_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Fails early when we cannot write the executable or its directory.
fn check_writable(directory: &Path, exe: &Path) -> Result<(), UpdateError> {
    let probe = directory.join(format!(".brainmaker-probe-{}", std::process::id()));
    fs::write(&probe, b"").map_err(|error| UpdateError::NotWritable {
        directory: directory.to_path_buf(),
        program: exe.to_path_buf(),
        error,
    })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), UpdateError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|source| {
        UpdateError::NotExecutable {
            path: path.to_path_buf(),
            source,
        }
    })
}

/// Runs the staged binary with `--version` and checks what it reports.
///
/// This catches a build for the wrong architecture, a truncated file, and a
/// manifest whose version does not match the binary it points at. The whole
/// line is compared, because `0.1.1` is a part of `0.1.10`. The staged file
/// already passed the checksum, and it is the file we are about to make the
/// user's binary, so running it adds no new trust.
fn verify_runs(staged: &Path, expected_version: &str) -> Result<(), UpdateError> {
    let reported = version_line(staged)?;
    if !reports_version(&reported, expected_version) {
        return Err(UpdateError::OtherVersion {
            expected: expected_version.to_string(),
            reported,
        });
    }

    Ok(())
}

/// Runs `program --version`, and returns the line that it prints.
fn version_line(program: &Path) -> Result<String, UpdateError> {
    let output = std::process::Command::new(program)
        .arg("--version")
        .output()
        .map_err(|source| UpdateError::DoesNotRun {
            path: program.to_path_buf(),
            source,
        })?;

    if !output.status.success() {
        return Err(UpdateError::Exited {
            path: program.to_path_buf(),
            status: output.status,
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// True when `output` is the line that `brainmaker --version` prints for
/// `expected_version`.
///
/// The line is `brainmaker <version>`, and nothing else may differ. White
/// space around it, such as the `\r` of a Windows line end, does not count.
fn reports_version(output: &str, expected_version: &str) -> bool {
    output.trim() == format!("brainmaker {expected_version}")
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::time::Instant;

    use super::*;
    use crate::cause::chain;
    use crate::testutil::{self, Route, Server, Signer};

    fn build() -> Build {
        Build {
            sha256: "0".repeat(64),
        }
    }

    #[test]
    fn builds_a_platform_key() {
        let key = platform_key();
        assert!(key.contains('-'), "got {key}");
        assert!(!key.contains("macos"), "got {key}");
        assert!(!key.contains("aarch64"), "got {key}");
    }

    #[test]
    fn the_manifest_type_carries_no_url() {
        // The download address is derived from the base URL, so a published
        // manifest names no host. This test fails if a `url` field returns.
        let source = include_str!("selfupdate.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("selfupdate.rs has a non-test section");
        let build_struct = production
            .split("pub struct Build {")
            .nth(1)
            .and_then(|rest| rest.split('}').next())
            .expect("selfupdate.rs declares Build");
        assert!(
            !build_struct.contains("url"),
            "Build must carry no URL, got {build_struct:?}"
        );
    }

    #[test]
    fn accepts_only_a_well_formed_checksum() {
        let mut b = build();
        b.sha256 = "A".repeat(64);
        assert_eq!(b.checksum().unwrap(), "a".repeat(64));

        b.sha256 = "abc".to_string();
        assert!(b.checksum().is_err());

        b.sha256 = "z".repeat(64);
        assert!(b.checksum().is_err());

        b.sha256 = String::new();
        assert!(b.checksum().is_err());
    }

    #[test]
    fn parses_a_manifest() {
        let text = r#"{
            "version": "0.2.0",
            "platforms": {
                "darwin-arm64": {
                    "sha256": "9f2c0000000000000000000000000000000000000000000000000000000000ab"
                }
            }
        }"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.platforms.len(), 1);
        assert!(manifest.platforms.contains_key("darwin-arm64"));
    }

    #[test]
    fn parses_an_envelope_and_the_manifest_inside_it() {
        // The payload is a string, so the signature covers the bytes the server
        // served and no canonicalisation rule takes part.
        let text = r#"{
            "payload": "{\"version\":\"0.2.0\",\"platforms\":{}}",
            "signature": "ab12"
        }"#;
        let envelope: Envelope = serde_json::from_str(text).unwrap();
        assert_eq!(envelope.signature, "ab12");

        let manifest: Manifest = serde_json::from_str(&envelope.payload).unwrap();
        assert_eq!(manifest.version, "0.2.0");
    }

    #[test]
    fn swap_replaces_the_binary_and_restores_it_on_failure() {
        let dir = std::env::temp_dir().join(format!(
            "brainmaker-swap-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let exe = dir.join("brainmaker");
        let staged = dir.join("staged");
        let backup = dir.join("backup");

        fs::write(&exe, b"old").unwrap();
        fs::write(&staged, b"new").unwrap();
        swap(&exe, &staged, &backup).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");

        // A missing staged file must leave the binary in place.
        let missing = dir.join("absent");
        assert!(swap(&exe, &missing, &backup).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"new");

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A software manifest for `version`, with one build for each of `platforms`.
    fn manifest(version: &str, platforms: &[&str]) -> String {
        let builds: serde_json::Map<String, serde_json::Value> = platforms
            .iter()
            .map(|platform| {
                (
                    platform.to_string(),
                    serde_json::json!({ "sha256": "c".repeat(64) }),
                )
            })
            .collect();
        serde_json::json!({ "version": version, "platforms": builds }).to_string()
    }

    /// Runs `check` against a server that publishes `payload`, signed by `signer`.
    fn check_against(signer: &Signer, payload: &str) -> Result<Check, UpdateError> {
        let server = Server::start(vec![Route::get(
            "/software/brainmaker",
            signer.envelope(payload),
        )]);
        let dir = testutil::temp_dir("update-check");
        let result = check(&Config::for_test(&dir, &server.base()));
        fs::remove_dir_all(&dir).unwrap();
        result
    }

    #[test]
    fn offers_a_newer_version_for_this_platform() {
        let signer = Signer::new();
        signer.trust();
        let platform = platform_key();
        let payload = manifest("999.0.0", &[platform.as_str()]);

        match check_against(&signer, &payload).unwrap() {
            Check::Newer {
                latest,
                platform: offered_for,
                build,
            } => {
                assert_eq!(latest, "999.0.0");
                assert_eq!(offered_for, platform);
                assert_eq!(build.sha256, "c".repeat(64));
            }
            other => panic!("expected a newer version, got {other:?}"),
        }
    }

    #[test]
    fn offers_nothing_for_the_running_version() {
        let signer = Signer::new();
        signer.trust();
        let platform = platform_key();
        let payload = manifest(CURRENT_VERSION, &[platform.as_str()]);

        match check_against(&signer, &payload).unwrap() {
            Check::UpToDate { version, build, .. } => {
                assert_eq!(version, CURRENT_VERSION);
                assert!(build.is_some(), "the manifest lists this platform");
            }
            other => panic!("expected the running version to stand, got {other:?}"),
        }
    }

    #[test]
    fn offers_nothing_for_an_older_version() {
        // A replayed manifest from an earlier release, which carries a valid
        // signature, must not move the binary back.
        let signer = Signer::new();
        signer.trust();
        let platform = platform_key();
        let payload = manifest("0.0.1", &[platform.as_str()]);

        match check_against(&signer, &payload).unwrap() {
            Check::UpToDate { version, .. } => assert_eq!(version, "0.0.1"),
            other => panic!("expected no update, got {other:?}"),
        }
    }

    #[test]
    fn names_the_platforms_when_this_one_is_absent() {
        let signer = Signer::new();
        signer.trust();
        let payload = manifest("999.0.0", &["plan9-mips"]);

        match check_against(&signer, &payload).unwrap() {
            Check::NewerElsewhere {
                latest,
                platform,
                offered,
            } => {
                assert_eq!(latest, "999.0.0");
                assert_eq!(platform, platform_key());
                assert_eq!(offered, vec!["plan9-mips".to_string()]);
            }
            other => panic!("expected a version for other platforms, got {other:?}"),
        }
    }

    #[test]
    fn refuses_a_manifest_that_the_content_key_signed() {
        // The harness makes the client trust one key for both documents, so it
        // cannot give the content key a role of its own. This test covers the
        // rule one level down: a manifest that a key outside the trusted set
        // signed is refused. `the_two_key_lists_share_no_key` covers the rule
        // that the content key is not in the software list.
        let signer = Signer::new();
        Signer::new().trust();
        let platform = platform_key();
        let payload = manifest("999.0.0", &[platform.as_str()]);

        let error = check_against(&signer, &payload).unwrap_err();

        let text = chain(&error);
        assert!(
            text.contains("cannot trust the software manifest"),
            "got {text}"
        );
    }

    #[test]
    fn refuses_a_version_with_a_forbidden_character() {
        let signer = Signer::new();
        signer.trust();
        let platform = platform_key();
        let payload = manifest("1.0.0/../x", &[platform.as_str()]);

        let error = check_against(&signer, &payload).unwrap_err();

        let text = chain(&error);
        assert!(text.contains("invalid version string"), "got {text}");
    }

    #[test]
    fn accepts_the_exact_version_line() {
        assert!(reports_version("brainmaker 0.1.1", "0.1.1"));
        assert!(reports_version("brainmaker 0.1.1\n", "0.1.1"));
        // A Windows line end.
        assert!(reports_version("brainmaker 0.1.1\r\n", "0.1.1"));
    }

    #[test]
    fn refuses_a_version_that_only_starts_the_same() {
        // `0.1.1` is a part of `0.1.10`, which a plain substring check misses.
        assert!(!reports_version("brainmaker 0.1.10", "0.1.1"));
        assert!(!reports_version("brainmaker 0.1.10\n", "0.1.1"));
        assert!(!reports_version("brainmaker 0.1.1", "0.1.10"));
    }

    #[test]
    fn refuses_another_program_name() {
        assert!(!reports_version("other 0.1.1", "0.1.1"));
    }

    #[test]
    fn removes_the_files_of_a_stopped_update_and_nothing_else() {
        let dir = testutil::temp_dir("update-leftovers");
        for name in [
            ".brainmaker-update-123",
            ".brainmaker-probe-9",
            ".brainmaker-old",
            "brainmaker",
            "notes.txt",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }

        remove_leftovers(&dir);

        assert!(!dir.join(".brainmaker-update-123").exists());
        assert!(!dir.join(".brainmaker-probe-9").exists());
        assert!(dir.join(".brainmaker-old").exists());
        assert!(dir.join("brainmaker").exists());
        assert!(dir.join("notes.txt").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_backup_stays_while_the_program_is_missing() {
        let dir = testutil::temp_dir("update-backup");
        let exe = dir.join("brainmaker");
        let backup = dir.join(".brainmaker-old");
        fs::write(&backup, b"old").unwrap();

        drop_backup(&exe, &backup);
        assert_eq!(fs::read(&backup).unwrap(), b"old");

        fs::write(&exe, b"new").unwrap();
        drop_backup(&exe, &backup);
        assert!(!backup.exists());
        assert_eq!(fs::read(&exe).unwrap(), b"new");

        fs::remove_dir_all(&dir).unwrap();
    }

    /// A program that reports the version 9.9.9.
    #[cfg(unix)]
    const SCRIPT: &str = "#!/bin/sh\necho 'brainmaker 9.9.9'\n";

    /// A program to replace, in a directory of its own outside the root, and a
    /// server that offers another one as version 9.9.9.
    #[cfg(unix)]
    struct Installed {
        dir: PathBuf,
        exe: PathBuf,
        config: Config,
        /// Every file that [`Installed::put`] wrote, to build `dir` again.
        files: Vec<(PathBuf, &'static str)>,
        _server: Server,
    }

    #[cfg(unix)]
    impl Installed {
        fn offered(program: &str) -> Self {
            let server = Server::start(vec![Route::get(
                &format!("/software/brainmaker-9.9.9-{}", platform_key()),
                program,
            )]);
            let dir = testutil::temp_dir("update-apply");
            let exe = dir.join("programs").join("brainmaker");
            let mut installed = Self {
                config: Config::for_test(&dir.join("root"), &server.base()),
                dir,
                exe: exe.clone(),
                files: Vec::new(),
                _server: server,
            };
            installed.put(exe, "old");
            installed
        }

        /// Writes a file that is there before the update runs.
        fn put(&mut self, path: PathBuf, text: &'static str) {
            self.files.push((path, text));
            self.write_files();
        }

        fn write_files(&self) {
            for (path, text) in &self.files {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
        }

        /// Runs the update with a manifest that names the digest of `described`.
        ///
        /// Another test that starts a process at the wrong moment gives its
        /// child a copy of the open staged file, and holds it for a moment. The
        /// system then refuses to run that file with `ExecutableFileBusy`. So
        /// that one error, and no other, starts the update again, for a few
        /// seconds at most. A failed try removes files, so each new try starts
        /// from a directory that is built again.
        fn update(&self, described: &str) -> Result<PathBuf, UpdateError> {
            let build = Build {
                sha256: testutil::sha256_hex(described.as_bytes()),
            };
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let result = apply_to(&self.exe, &self.config, "9.9.9", &build, &|_| {});
                let busy = matches!(
                    &result,
                    Err(UpdateError::DoesNotRun { source, .. })
                        if source.kind() == std::io::ErrorKind::ExecutableFileBusy
                );
                if !busy || Instant::now() >= deadline {
                    return result;
                }
                std::thread::sleep(Duration::from_millis(5));
                fs::remove_dir_all(&self.dir).unwrap();
                self.write_files();
            }
        }

        /// Checks that the program holds `expected`, and that no other file is
        /// in its directory.
        fn holds_only(&self, expected: &str) {
            assert_eq!(fs::read_to_string(&self.exe).unwrap(), expected);
            let names: Vec<_> = fs::read_dir(self.exe.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names, ["brainmaker"]);
        }
    }

    #[cfg(unix)]
    impl Drop for Installed {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_update_replaces_the_program_and_leaves_no_file_behind() {
        use std::os::unix::fs::PermissionsExt;

        let mut installed = Installed::offered(SCRIPT);
        // An older version of brainmaker can have left its backup.
        installed.put(installed.exe.with_file_name(".brainmaker-old"), "older");

        let replaced = installed.update(SCRIPT).unwrap();

        assert_eq!(replaced, installed.exe);
        installed.holds_only(SCRIPT);
        let mode = fs::metadata(&installed.exe).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    #[cfg(unix)]
    fn an_update_replaces_the_copy_that_the_hook_runs() {
        let mut installed = Installed::offered(SCRIPT);
        let copy = crate::link::installed_program(installed.config.root());
        installed.put(copy.clone(), "old");

        installed.update(SCRIPT).unwrap();

        installed.holds_only(SCRIPT);
        assert_eq!(fs::read_to_string(&copy).unwrap(), SCRIPT);
    }

    #[test]
    #[cfg(unix)]
    fn an_update_with_another_checksum_keeps_the_program() {
        let installed = Installed::offered(SCRIPT);

        let error = installed.update("another program").unwrap_err();

        assert!(matches!(error, UpdateError::Digest(_)), "got {error:?}");
        installed.holds_only("old");
    }

    #[test]
    #[cfg(unix)]
    fn an_update_that_reports_another_version_keeps_the_program() {
        let program = "#!/bin/sh\necho 'brainmaker 9.9.8'\n";
        let installed = Installed::offered(program);

        let error = installed.update(program).unwrap_err();

        assert!(
            matches!(error, UpdateError::OtherVersion { .. }),
            "got {error:?}"
        );
        installed.holds_only("old");
    }

    #[test]
    #[cfg(unix)]
    fn an_update_that_exits_with_a_failure_keeps_the_program() {
        let program = "#!/bin/sh\necho 'brainmaker 9.9.9'\nexit 3\n";
        let installed = Installed::offered(program);

        let error = installed.update(program).unwrap_err();

        assert!(matches!(error, UpdateError::Exited { .. }), "got {error:?}");
        installed.holds_only("old");
    }

    #[test]
    #[cfg(unix)]
    fn an_update_waits_for_no_second_update() {
        let installed = Installed::offered(SCRIPT);
        let _held = crate::lock::acquire(&installed.config.update_lock_file(), Duration::ZERO)
            .unwrap()
            .expect("nothing else holds the lock");

        let error = installed.update(SCRIPT).unwrap_err();

        assert!(matches!(error, UpdateError::Busy { .. }), "got {error:?}");
        installed.holds_only("old");
    }

    /// The program that the repair tests run, which the manifest names.
    #[cfg(unix)]
    const PUBLISHED: &str = "#!/bin/sh\necho 'the published build'\n";

    /// Repairs a copy that holds `copy`, or no copy at all, with a manifest that
    /// names the digest of `described`. Returns the answer of the repair and what
    /// the copy holds afterwards.
    #[cfg(unix)]
    fn repair(copy: Option<&str>, described: &str) -> (bool, Option<String>) {
        use std::os::unix::fs::PermissionsExt;

        let dir = testutil::temp_dir("update-repair");
        let config = Config::for_test(&dir.join("root"), "http://127.0.0.1:9");
        fs::create_dir_all(config.root()).unwrap();
        let exe = dir.join("brainmaker");
        fs::write(&exe, PUBLISHED).unwrap();

        let installed = crate::link::installed_program(config.root());
        if let Some(text) = copy {
            fs::create_dir_all(installed.parent().unwrap()).unwrap();
            fs::write(&installed, text).unwrap();
            fs::set_permissions(&installed, fs::Permissions::from_mode(0o755)).unwrap();
            wait_until_it_can_run(&installed);
        }

        let build = Build {
            sha256: testutil::sha256_hex(described.as_bytes()),
        };
        let repaired = repair_copy_from(&exe, &config, &build, &|_| {}).unwrap();

        let after = fs::read_to_string(&installed).ok();
        fs::remove_dir_all(&dir).unwrap();
        (repaired, after)
    }

    /// Waits while a child of another test holds `program` open for writing, as
    /// [`Installed::update`] explains. The repair would take that for damage.
    #[cfg(unix)]
    fn wait_until_it_can_run(program: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(
            version_line(program),
            Err(UpdateError::DoesNotRun { source, .. })
                if source.kind() == std::io::ErrorKind::ExecutableFileBusy
        ) && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_current_program_replaces_an_older_copy() {
        let older = "#!/bin/sh\necho 'brainmaker 0.0.1'\n";

        let (repaired, copy) = repair(Some(older), PUBLISHED);

        assert!(repaired);
        assert_eq!(copy.as_deref(), Some(PUBLISHED));
    }

    #[test]
    #[cfg(unix)]
    fn a_current_program_replaces_a_copy_that_does_not_run() {
        let (repaired, copy) = repair(Some("\u{1}no program"), PUBLISHED);

        assert!(repaired);
        assert_eq!(copy.as_deref(), Some(PUBLISHED));
    }

    #[test]
    #[cfg(unix)]
    fn a_newer_copy_stays() {
        let newer = "#!/bin/sh\necho 'brainmaker 99.0.0'\n";

        let (repaired, copy) = repair(Some(newer), PUBLISHED);

        assert!(!repaired);
        assert_eq!(copy.as_deref(), Some(newer));
    }

    #[test]
    #[cfg(unix)]
    fn a_program_that_the_manifest_does_not_name_is_not_installed() {
        let older = "#!/bin/sh\necho 'brainmaker 0.0.1'\n";

        let (repaired, copy) = repair(Some(older), "another program");

        assert!(!repaired);
        assert_eq!(copy.as_deref(), Some(older));
    }

    #[test]
    #[cfg(unix)]
    fn no_copy_appears_where_link_never_ran() {
        let (repaired, copy) = repair(None, PUBLISHED);

        assert!(!repaired);
        assert_eq!(copy, None);
    }
}
