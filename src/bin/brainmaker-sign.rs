// SPDX-License-Identifier: GPL-3.0-or-later
//
// brainmaker — keeps ~/.brainmaker/content in step with the content API.
// Copyright (C) 2026 atom7xyz
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Key generation and manifest signing for brainmaker.
//!
//! This tool is not part of the shipped binary. It builds only when you ask for
//! the `sign` feature:
//!
//! ```text
//! cargo run --features sign --bin brainmaker-sign -- keygen signing.key
//! cargo run --features sign --bin brainmaker-sign -- sign signing.key dist/manifest.json dist/manifest.signed.json
//! ```
//!
//! The tool uses `ring`, which the crate already depends on, so signing needs
//! no OpenSSL. That matters on macOS, whose system `LibreSSL` does not sign
//! Ed25519 reliably.

use std::env::VarError;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ring::digest::{SHA256, digest};
use ring::error::KeyRejected;
use ring::rand::SystemRandom;
use ring::signature::{self, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Environment variable that carries the PKCS#8 key as hexadecimal.
///
/// Pass `-` in place of the key file to read it. CI uses this form, so the key
/// never touches the runner's disk.
const KEY_ENV: &str = "BRAINMAKER_SIGNING_KEY";

/// Length of a content hash. The client holds the same value as `HASH_LEN`
/// in src/config.rs, and a test below fails when the two differ.
const HASH_LEN: usize = 8;

/// Largest archive that the client installs. The client holds the same
/// value as `MAX_ARCHIVE_BYTES` in src/config.rs, and a test below fails
/// when the two differ.
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

const HELP: &str = "\
brainmaker-sign — generate a signing key, and sign what brainmaker installs

USAGE:
    brainmaker-sign keygen <KEY-FILE>
    brainmaker-sign sign <KEY-FILE|-> <MANIFEST-FILE> <ENVELOPE-FILE>
    brainmaker-sign sign-content <KEY-FILE|-> <ARCHIVE> <HASH> <ENVELOPE-FILE> [SEQUENCE]
    brainmaker-sign verify <ENVELOPE-FILE> <PUBLIC-KEY>...

COMMANDS:
    keygen        Write a new PKCS#8 Ed25519 key, and print its public key
    sign          Wrap a software manifest and its signature into the envelope
                  that brainmaker downloads
    sign-content  Digest a content archive and sign the result, giving the
                  envelope that {base}/content/latest returns. The payload
                  carries a sequence, which is the time of signing unless
                  SEQUENCE names one. A client installs only a release with
                  a higher sequence than the one it holds.
    verify        Check an envelope against one or more public keys, the way
                  brainmaker checks it. Run this before you publish.

KEY-FILE:
    A path holding the PKCS#8 key as hexadecimal. Pass - to read the key from
    the environment variable BRAINMAKER_SIGNING_KEY instead.

The printed public key goes into one list in src/signature.rs: PUBLIC_KEYS
for the key that signs the software manifest, CONTENT_KEYS for the key that
signs a content release, and REMOVAL_KEYS for the key that brainmaker admin
retire signs with. Use one key for one list. Keep each private key off every
machine that serves the API.
";

/// The body that `GET {base}/software/brainmaker` returns.
#[derive(Debug, Serialize, Deserialize)]
struct Envelope {
    payload: String,
    signature: String,
}

/// A command that failed. No variant holds a private key, or a part of one.
#[derive(Debug, Error)]
enum SignError {
    #[error("unknown arguments; run brainmaker-sign --help")]
    Arguments,
    #[error("cannot generate a key")]
    Generate,
    #[error("cannot read the generated key: {0}")]
    GeneratedKey(KeyRejected),
    #[error(
        "{} already exists. Signing with a new key needs a key rotation, \
         so move the old file aside on purpose.",
        path.display()
    )]
    KeyExists { path: PathBuf },
    /// `step` is what the tool does with the file, after `cannot`.
    #[error("cannot {step} {}", path.display())]
    File {
        step: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{} is not a usable manifest", path.display())]
    UnusableManifest { path: PathBuf, source: PayloadError },
    #[error("cannot write the envelope")]
    Envelope(#[source] serde_json::Error),
    #[error("cannot write the content release")]
    Release(#[source] serde_json::Error),
    #[error("the sequence {given:?} is not a whole number")]
    Sequence { given: String },
    #[error("the clock reads a time before 1970")]
    Clock,
    #[error(transparent)]
    Payload(#[from] PayloadError),
    #[error("{} is empty", archive.display())]
    EmptyArchive { archive: PathBuf },
    #[error(
        "{} is {size} bytes, past the limit of {MAX_ARCHIVE_BYTES} that every client applies",
        archive.display()
    )]
    ArchiveTooLarge { archive: PathBuf, size: usize },
    #[error("{} is not a signed envelope", path.display())]
    NotAnEnvelope {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("the envelope carries a malformed signature")]
    Signature(#[source] HexError),
    #[error("the signature is {size} bytes, and an Ed25519 signature is 64")]
    SignatureLength { size: usize },
    #[error("public key {index} is not hexadecimal")]
    PublicKey { index: usize, source: HexError },
    #[error("public key {index} is {size} bytes, and an Ed25519 public key is 32")]
    PublicKeyLength { index: usize, size: usize },
    #[error(
        "{} verifies against none of the {keys} public key(s) given. \
         Every brainmaker that carries those keys would refuse this envelope.",
        envelope.display()
    )]
    NoKeyAccepts { envelope: PathBuf, keys: usize },
    #[error("{KEY_ENV} is not set: environment variable not found")]
    KeyNotSet,
    /// The error of the standard library would print the value, which is the
    /// key.
    #[error("{KEY_ENV} is not set: environment variable was not valid unicode")]
    KeyNotText,
    #[error("the signing key is not hexadecimal")]
    KeyNotHex(#[source] HexError),
    #[error("the signing key is not a PKCS#8 Ed25519 key: {0}")]
    NotAKey(KeyRejected),
}

/// A payload that no client could use.
#[derive(Debug, Error)]
enum PayloadError {
    #[error("the hash {hash:?} is not 8 alphanumeric ASCII characters")]
    Hash { hash: String },
    /// `what` names the payload at the start of the text.
    #[error("{what} is not valid JSON")]
    NotJson {
        what: &'static str,
        source: serde_json::Error,
    },
    #[error("the signed payload is not a usable {kind}")]
    Unusable {
        kind: &'static str,
        source: Box<PayloadError>,
    },
    #[error(
        "the signed payload is neither a software manifest, which carries \"platforms\", \
         nor a content release, which carries \"sha256\""
    )]
    Unknown,
    #[error("the {what} has no {field:?} {kind}")]
    Missing {
        what: &'static str,
        field: &'static str,
        kind: &'static str,
    },
    #[error("the content release carries the invalid SHA-256 {sha256:?}")]
    ReleaseDigest { sha256: String },
    #[error("the content release claims a size of 0 bytes")]
    EmptyRelease,
    #[error(
        "the content release claims {size} bytes, past the limit of \
         {MAX_ARCHIVE_BYTES} that every client applies"
    )]
    ReleaseTooLarge { size: u64 },
    #[error("the content release carries a \"sequence\" that is not a whole number")]
    ReleaseSequence,
    #[error("the content release carries a \"url\", and brainmaker derives the address itself")]
    ReleaseUrl,
    #[error(
        "the manifest version {version:?} is not 1 to 64 characters of ASCII letters, \
         digits, dots, hyphens, and plus signs, so every client would refuse it"
    )]
    Version { version: String },
    #[error("the manifest names no platform")]
    NoPlatform,
    #[error("the platform {platform} has no \"sha256\" string")]
    NoBuildDigest { platform: String },
    #[error("the platform {platform} carries the invalid SHA-256 {sha256:?}")]
    BuildDigest { platform: String, sha256: String },
}

/// A text that is not hexadecimal.
#[derive(Debug, Error)]
enum HexError {
    #[error("the value has an odd number of characters")]
    OddLength,
    #[error("{0:?} is not a hexadecimal character")]
    Character(char),
}

/// Names the step and the path in the error of a file operation.
fn at(step: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> SignError {
    let path = path.to_path_buf();
    move |source| SignError::File { step, path, source }
}

/// The text of `error` and of each error under it, joined by colons.
fn chain(error: &dyn std::error::Error) -> String {
    use std::fmt::Write;

    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        let _ = write!(text, ": {error}");
        source = error.source();
    }
    text
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = args.iter().map(String::as_str).collect();

    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {}", chain(&error));
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<(), SignError> {
    match args {
        [] | ["-h" | "--help"] => {
            print!("{HELP}");
            Ok(())
        }
        ["keygen", key_file] => keygen(Path::new(key_file)),
        ["sign", key, manifest, envelope] => sign(key, Path::new(manifest), Path::new(envelope)),
        ["sign-content", key, archive, hash, envelope] => {
            sign_content(key, Path::new(archive), hash, Path::new(envelope), None)
        }
        ["sign-content", key, archive, hash, envelope, sequence] => sign_content(
            key,
            Path::new(archive),
            hash,
            Path::new(envelope),
            Some(sequence),
        ),
        ["verify", envelope, keys @ ..] if !keys.is_empty() => verify(Path::new(envelope), keys),
        _ => Err(SignError::Arguments),
    }
}

/// Writes a new key, and prints the public half.
fn keygen(key_file: &Path) -> Result<(), SignError> {
    use std::io::Write;

    let pkcs8 =
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| SignError::Generate)?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(SignError::GeneratedKey)?;

    let mut file = match create_owner_only(key_file) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(SignError::KeyExists {
                path: key_file.to_path_buf(),
            });
        }
        Err(error) => return Err(at("create", key_file)(error)),
    };
    file.write_all(hex(pkcs8.as_ref()).as_bytes())
        .map_err(at("write", key_file))?;

    println!("Wrote the private key to {}.", key_file.display());
    println!();
    println!("Add this line to the one list that the key is for, in src/signature.rs:");
    println!("PUBLIC_KEYS for software, CONTENT_KEYS for content, or REMOVAL_KEYS for");
    println!("the key that brainmaker admin retire signs with.");
    println!("    \"{}\",", hex(pair.public_key().as_ref()));
    println!();
    println!(
        "Then commit it, and keep {} off every server.",
        key_file.display()
    );
    Ok(())
}

/// Creates `path` for writing, readable by its owner alone.
///
/// The file gets its mode when it is created, so no moment exists at which
/// another account can read the key. `create_new` fails when anything is
/// already at the path, a symbolic link included, so a key is never
/// written through a link to another place.
#[cfg(unix)]
fn create_owner_only(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_owner_only(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Signs a manifest and writes the envelope.
fn sign(key: &str, manifest_file: &Path, envelope_file: &Path) -> Result<(), SignError> {
    let pair = load_key(key)?;

    let payload = std::fs::read_to_string(manifest_file).map_err(at("read", manifest_file))?;

    // Refuse to sign a file that brainmaker could not use. A signature over
    // broken JSON would fail only at the client, after publication.
    check_manifest(&payload).map_err(|source| SignError::UnusableManifest {
        path: manifest_file.to_path_buf(),
        source,
    })?;

    let envelope = Envelope {
        signature: hex(pair.sign(payload.as_bytes()).as_ref()),
        payload,
    };

    let text = serde_json::to_string_pretty(&envelope).map_err(SignError::Envelope)?;
    std::fs::write(envelope_file, format!("{text}\n")).map_err(at("write", envelope_file))?;

    println!(
        "Signed {} into {}.",
        manifest_file.display(),
        envelope_file.display()
    );
    println!("Public key: {}", hex(pair.public_key().as_ref()));
    println!(
        "Serve {} as {{base}}/software/brainmaker.",
        envelope_file.display()
    );
    Ok(())
}

/// Digests `archive` and signs a content release that describes it.
///
/// The signed payload carries the hash, the digest, the size, and a sequence,
/// and no URL. The client derives the download address from its own base URL,
/// so a signed release cannot move the download to another host — the rule the
/// software manifest already follows.
///
/// The sequence orders the releases, and a client installs a release only when
/// its sequence is higher than the one it holds. `sequence` names one. With
/// `None`, the sequence is the time of signing in seconds since the Unix epoch,
/// so a release signed later always carries a higher value.
fn sign_content(
    key: &str,
    archive: &Path,
    hash: &str,
    envelope_file: &Path,
    sequence: Option<&str>,
) -> Result<(), SignError> {
    let pair = load_key(key)?;

    check_hash(hash)?;
    let sequence: u64 = match sequence {
        Some(text) => text.parse().map_err(|_| SignError::Sequence {
            given: text.to_string(),
        })?,
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| SignError::Clock)?
            .as_secs(),
    };
    let bytes = std::fs::read(archive).map_err(at("read", archive))?;
    if bytes.is_empty() {
        return Err(SignError::EmptyArchive {
            archive: archive.to_path_buf(),
        });
    }
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(SignError::ArchiveTooLarge {
            archive: archive.to_path_buf(),
            size: bytes.len(),
        });
    }

    let sha256 = hex(digest(&SHA256, &bytes).as_ref());

    // The signature covers these exact bytes, and the client checks them
    // before it parses them. The field order therefore only has to stay put
    // after signing, which serialising once here guarantees.
    let payload = serde_json::to_string(&serde_json::json!({
        "hash": hash,
        "sha256": sha256,
        "size_bytes": bytes.len(),
        "sequence": sequence,
    }))
    .map_err(SignError::Release)?;

    let envelope = Envelope {
        signature: hex(pair.sign(payload.as_bytes()).as_ref()),
        payload,
    };

    let text = serde_json::to_string_pretty(&envelope).map_err(SignError::Envelope)?;
    std::fs::write(envelope_file, format!("{text}\n")).map_err(at("write", envelope_file))?;

    println!(
        "Signed {} ({} bytes, sha256 {sha256}, sequence {sequence}) into {}.",
        archive.display(),
        bytes.len(),
        envelope_file.display()
    );
    println!("Public key: {}", hex(pair.public_key().as_ref()));
    println!("Publish its payload and signature with the archive, so that");
    println!("{{base}}/content/latest returns both.");
    Ok(())
}

/// Rejects a hash that brainmaker's `validate_hash` would reject.
///
/// Eight alphanumeric ASCII characters, which is what synapsis derives from
/// the first 8 characters of the archive digest.
fn check_hash(hash: &str) -> Result<(), PayloadError> {
    if hash.len() != HASH_LEN || !hash.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(PayloadError::Hash {
            hash: hash.to_string(),
        });
    }
    Ok(())
}

/// Checks an envelope against `keys`, the way brainmaker checks it.
///
/// Run this before you publish. It catches a manifest signed with a key that no
/// released binary trusts, which would otherwise stop every self-update.
fn verify(envelope_file: &Path, keys: &[&str]) -> Result<(), SignError> {
    let text = std::fs::read_to_string(envelope_file).map_err(at("read", envelope_file))?;
    let envelope: Envelope =
        serde_json::from_str(&text).map_err(|source| SignError::NotAnEnvelope {
            path: envelope_file.to_path_buf(),
            source,
        })?;

    let signature_bytes = decode_hex(envelope.signature.trim()).map_err(SignError::Signature)?;
    if signature_bytes.len() != 64 {
        return Err(SignError::SignatureLength {
            size: signature_bytes.len(),
        });
    }

    for (index, key) in keys.iter().enumerate() {
        let key_bytes =
            decode_hex(key.trim()).map_err(|source| SignError::PublicKey { index, source })?;
        if key_bytes.len() != 32 {
            return Err(SignError::PublicKeyLength {
                index,
                size: key_bytes.len(),
            });
        }

        let public_key = UnparsedPublicKey::new(&signature::ED25519, key_bytes);
        if public_key
            .verify(envelope.payload.as_bytes(), &signature_bytes)
            .is_ok()
        {
            let kind = check_payload(&envelope.payload)?;
            println!(
                "{} verifies against public key {index} ({key}).",
                envelope_file.display()
            );
            println!("The signed payload is {kind}.");
            return Ok(());
        }
    }

    Err(SignError::NoKeyAccepts {
        envelope: envelope_file.to_path_buf(),
        keys: keys.len(),
    })
}

/// Reads the key from a file, or from [`KEY_ENV`] when `key` is `-`.
fn load_key(key: &str) -> Result<Ed25519KeyPair, SignError> {
    let text = if key == "-" {
        std::env::var(KEY_ENV).map_err(|error| key_not_read(&error))?
    } else {
        std::fs::read_to_string(key).map_err(at("read", Path::new(key)))?
    };

    let bytes = decode_hex(text.trim()).map_err(SignError::KeyNotHex)?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(SignError::NotAKey)
}

/// The error for a variable that gave no key. It drops the value, which the
/// error of the standard library holds and prints.
fn key_not_read(error: &VarError) -> SignError {
    match error {
        VarError::NotPresent => SignError::KeyNotSet,
        VarError::NotUnicode(_) => SignError::KeyNotText,
    }
}

/// Names the shape of a signed payload, or fails when it is neither shape.
///
/// One envelope carries a software manifest, and another carries a content
/// release. Both reach the same route pattern and the same signature check, so
/// `verify` accepts either and says which it read. Guessing wrong would let a
/// content release pass as a manifest.
fn check_payload(text: &str) -> Result<&'static str, PayloadError> {
    let value: serde_json::Value = json(text, "the signed payload")?;

    if value.get("platforms").is_some() {
        check_manifest(text).map_err(|source| PayloadError::Unusable {
            kind: "software manifest",
            source: Box::new(source),
        })?;
        return Ok("a software manifest");
    }
    if value.get("sha256").is_some() {
        check_content(text).map_err(|source| PayloadError::Unusable {
            kind: "content release",
            source: Box::new(source),
        })?;
        return Ok("a content release");
    }
    Err(PayloadError::Unknown)
}

/// Parses `text`. `what` names it in the error.
fn json(text: &str, what: &'static str) -> Result<serde_json::Value, PayloadError> {
    serde_json::from_str(text).map_err(|source| PayloadError::NotJson { what, source })
}

/// Fails for a content release that brainmaker could not use.
fn check_content(text: &str) -> Result<(), PayloadError> {
    let value: serde_json::Value = json(text, "the content release")?;

    let missing = |field, kind| PayloadError::Missing {
        what: "content release",
        field,
        kind,
    };
    let hash = value
        .get("hash")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| missing("hash", "string"))?;
    check_hash(hash)?;

    let sha256 = value
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| missing("sha256", "string"))?;
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(PayloadError::ReleaseDigest {
            sha256: sha256.to_string(),
        });
    }

    let size = value
        .get("size_bytes")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| missing("size_bytes", "number"))?;
    if size == 0 {
        return Err(PayloadError::EmptyRelease);
    }
    if size > MAX_ARCHIVE_BYTES {
        return Err(PayloadError::ReleaseTooLarge { size });
    }

    // The sequence is optional, because a client accepts a release from a
    // signer that wrote none. When it is there, it must be a whole number,
    // because a client refuses a payload with a sequence that it cannot read.
    if value
        .get("sequence")
        .is_some_and(|sequence| sequence.as_u64().is_none())
    {
        return Err(PayloadError::ReleaseSequence);
    }

    // The client derives the download address from its own base URL, so a URL
    // here would be a URL the client ignores and an operator trusts.
    if value.get("url").is_some() {
        return Err(PayloadError::ReleaseUrl);
    }
    Ok(())
}

/// Fails when the manifest is not the shape brainmaker reads.
fn check_manifest(text: &str) -> Result<(), PayloadError> {
    let value: serde_json::Value = json(text, "the manifest")?;

    let missing = |field, kind| PayloadError::Missing {
        what: "manifest",
        field,
        kind,
    };
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| missing("version", "string"))?;
    if !usable_version(version) {
        return Err(PayloadError::Version {
            version: version.to_string(),
        });
    }

    let platforms = value
        .get("platforms")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| missing("platforms", "object"))?;
    if platforms.is_empty() {
        return Err(PayloadError::NoPlatform);
    }

    // A build carries a checksum and nothing else. The client derives the
    // download address from its own base URL, so a manifest names no URL.
    for (key, build) in platforms {
        let sum = build
            .get("sha256")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| PayloadError::NoBuildDigest {
                platform: key.clone(),
            })?;
        if sum.len() != 64 || !sum.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(PayloadError::BuildDigest {
                platform: key.clone(),
                sha256: sum.to_string(),
            });
        }
    }

    Ok(())
}

/// True for a version string that the client accepts.
///
/// The same rule as `version::validate` in src/version.rs. A test below
/// fails when the two disagree.
fn usable_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+')
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn decode_hex(text: &str) -> Result<Vec<u8>, HexError> {
    if !text.len().is_multiple_of(2) {
        return Err(HexError::OddLength);
    }

    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let mut byte = 0u8;
        for half in pair {
            let value = match half {
                b'0'..=b'9' => half - b'0',
                b'a'..=b'f' => half - b'a' + 10,
                b'A'..=b'F' => half - b'A' + 10,
                other => return Err(HexError::Character(*other as char)),
            };
            byte = byte << 4 | value;
        }
        out.push(byte);
    }
    Ok(out)
}

// The client's own rules, compiled into the tests alone, so that the tests
// below can compare the signer against them.
#[cfg(test)]
#[path = "../version.rs"]
mod client_version;

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!(
            "brainmaker-sign-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    /// A software manifest with one platform, at `version`.
    fn manifest(version: &str) -> String {
        serde_json::json!({
            "version": version,
            "platforms": { "darwin-arm64": { "sha256": DIGEST } },
        })
        .to_string()
    }

    /// A content release that claims `size` bytes.
    fn release(size: u64) -> String {
        serde_json::json!({
            "hash": "abcd1234",
            "sha256": DIGEST,
            "size_bytes": size,
        })
        .to_string()
    }

    /// A content release whose "sequence" is `sequence`, whatever its type.
    fn release_with_sequence(sequence: &serde_json::Value) -> String {
        serde_json::json!({
            "hash": "abcd1234",
            "sha256": DIGEST,
            "size_bytes": 1024,
            "sequence": sequence,
        })
        .to_string()
    }

    /// The sequence in the payload of the envelope in `path`.
    ///
    /// Fails when the payload is not a content release that `check_content`
    /// accepts.
    fn signed_sequence(path: &Path) -> u64 {
        let text = std::fs::read_to_string(path).unwrap();
        let envelope: Envelope = serde_json::from_str(&text).unwrap();
        check_content(&envelope.payload).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&envelope.payload).unwrap();
        payload["sequence"]
            .as_u64()
            .expect("the payload carries a sequence")
    }

    #[test]
    fn the_version_rule_is_the_client_rule() {
        let nines_64 = "9".repeat(64);
        let nines_65 = "9".repeat(65);
        let samples = [
            "0.2.0",
            "1.0.0-rc.1+build9",
            "",
            "0.2.0; rm -rf /",
            "0.2.0\n",
            "v1",
            "1 0",
            "1.0.0/../x",
            nines_64.as_str(),
            nines_65.as_str(),
            "1.0.0é",
        ];
        for sample in samples {
            assert_eq!(
                usable_version(sample),
                client_version::validate(sample),
                "the signer and the client disagree about {sample:?}"
            );
        }
    }

    #[test]
    fn the_limits_are_the_client_limits() {
        let config = include_str!("../config.rs");
        assert!(
            config.contains("pub const HASH_LEN: usize = 8;"),
            "src/config.rs changed HASH_LEN, so change HASH_LEN in the signer"
        );
        assert!(
            config.contains("pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;"),
            "src/config.rs changed MAX_ARCHIVE_BYTES, so change MAX_ARCHIVE_BYTES in the signer"
        );
        assert_eq!(HASH_LEN, 8);
        assert_eq!(MAX_ARCHIVE_BYTES, 512 * 1024 * 1024);
    }

    #[test]
    fn refuses_a_manifest_version_that_the_client_refuses() {
        let error = check_manifest(&manifest("1.0.0 beta")).unwrap_err();
        assert!(
            error.to_string().contains("every client would refuse it"),
            "{error}"
        );
    }

    #[test]
    fn accepts_a_usable_manifest() {
        check_manifest(&manifest("0.2.0")).unwrap();
    }

    #[test]
    fn refuses_a_manifest_with_no_platform() {
        let text = serde_json::json!({ "version": "0.2.0", "platforms": {} }).to_string();
        let error = check_manifest(&text).unwrap_err();
        assert!(error.to_string().contains("names no platform"), "{error}");
    }

    #[test]
    fn refuses_a_platform_with_a_malformed_digest() {
        let samples = [
            String::from("abc"),
            "g".repeat(64),
            "a".repeat(63),
            "a".repeat(65),
        ];
        for sum in &samples {
            let text = serde_json::json!({
                "version": "0.2.0",
                "platforms": { "darwin-arm64": { "sha256": sum } },
            })
            .to_string();
            assert!(
                check_manifest(&text).is_err(),
                "accepted the digest {sum:?}"
            );
        }
    }

    #[test]
    fn refuses_a_content_release_past_the_client_limit() {
        check_content(&release(MAX_ARCHIVE_BYTES)).unwrap();

        let error = check_content(&release(MAX_ARCHIVE_BYTES + 1)).unwrap_err();
        assert!(
            error.to_string().contains("every client applies"),
            "{error}"
        );
    }

    #[test]
    fn refuses_a_content_release_that_carries_a_url() {
        let text = serde_json::json!({
            "hash": "abcd1234",
            "sha256": DIGEST,
            "size_bytes": 1024,
            "url": "https://example.invalid/content.zip",
        })
        .to_string();
        let error = check_content(&text).unwrap_err();
        assert!(error.to_string().contains("\"url\""), "{error}");
    }

    #[test]
    fn a_content_release_may_carry_a_sequence() {
        check_content(&release_with_sequence(&serde_json::json!(5))).unwrap();
        check_content(&release_with_sequence(&serde_json::json!(u64::MAX))).unwrap();

        // A release from a signer older than the sequence carries none.
        check_content(&release(1024)).unwrap();
    }

    #[test]
    fn refuses_a_sequence_that_is_not_a_number() {
        let samples = [
            serde_json::json!("5"),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!(null),
            serde_json::json!(true),
        ];
        for sample in samples {
            let error = check_content(&release_with_sequence(&sample)).unwrap_err();
            assert!(
                error.to_string().contains("\"sequence\""),
                "the sequence {sample} gave: {error}"
            );
        }
    }

    #[test]
    fn sign_content_writes_the_sequence_it_is_given_and_otherwise_the_time() {
        let base = temp_dir("sequence");
        let key_path = base.join("test.key");
        let archive_path = base.join("content.zip");
        let envelope_path = base.join("latest.json");
        let (key, archive, envelope) = (
            key_path.to_str().unwrap(),
            archive_path.to_str().unwrap(),
            envelope_path.to_str().unwrap(),
        );
        keygen(&key_path).unwrap();
        std::fs::write(&archive_path, b"archive bytes").unwrap();

        // A named sequence goes into the payload as it stands.
        run(&[
            "sign-content",
            key,
            archive,
            "abcd1234",
            envelope,
            "1760000000",
        ])
        .unwrap();
        assert_eq!(signed_sequence(&envelope_path), 1_760_000_000);

        // With none named, the sequence is the time of signing.
        let now = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let before = now();
        run(&["sign-content", key, archive, "abcd1234", envelope]).unwrap();
        let after = now();
        let written = signed_sequence(&envelope_path);
        assert!(
            before <= written && written <= after,
            "the sequence {written} lies outside the signing time, {before} to {after}"
        );

        // The envelope is one that `verify` accepts against the signing key.
        let public = hex(load_key(key).unwrap().public_key().as_ref());
        verify(&envelope_path, &[public.as_str()]).unwrap();

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn sign_content_refuses_a_sequence_that_is_not_a_whole_number() {
        let base = temp_dir("bad-sequence");
        let key_path = base.join("test.key");
        let archive_path = base.join("content.zip");
        let envelope_path = base.join("latest.json");
        let (key, archive, envelope) = (
            key_path.to_str().unwrap(),
            archive_path.to_str().unwrap(),
            envelope_path.to_str().unwrap(),
        );
        keygen(&key_path).unwrap();
        std::fs::write(&archive_path, b"archive bytes").unwrap();

        // The last one is one more than the largest whole number a u64 holds.
        let samples = ["", "abc", "-1", "1.5", "1e3", " 5", "18446744073709551616"];
        for text in samples {
            let error =
                run(&["sign-content", key, archive, "abcd1234", envelope, text]).unwrap_err();
            assert!(
                error.to_string().contains("is not a whole number"),
                "the sequence {text:?} gave: {error}"
            );
            assert!(
                !envelope_path.exists(),
                "an envelope was written for the sequence {text:?}"
            );
        }

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn names_the_kind_of_a_payload() {
        assert_eq!(
            check_payload(&manifest("0.2.0")).unwrap(),
            "a software manifest"
        );
        assert_eq!(check_payload(&release(1024)).unwrap(), "a content release");
        assert!(check_payload("{\"a\":1}").is_err());
    }

    #[test]
    fn decodes_hexadecimal() {
        assert_eq!(decode_hex("00ff10AB").unwrap(), [0x00, 0xff, 0x10, 0xab]);
        assert!(decode_hex("0").is_err());
        assert!(decode_hex("0g").is_err());
    }

    #[test]
    fn a_key_in_the_environment_reaches_no_error() {
        let error = key_not_read(&VarError::NotUnicode("the-private-key".into()));
        let shown = format!("{} {error:?}", chain(&error));
        assert!(shown.contains("not valid unicode"), "got {shown}");
        assert!(
            !shown.contains("the-private-key"),
            "the error holds the key"
        );
        assert_eq!(
            chain(&key_not_read(&VarError::NotPresent)),
            "BRAINMAKER_SIGNING_KEY is not set: environment variable not found"
        );
    }

    #[test]
    fn a_key_signs_and_the_envelope_verifies() {
        let base = temp_dir("sign");
        let key_path = base.join("test.key");
        let manifest_path = base.join("manifest.json");
        let envelope_path = base.join("manifest.signed.json");
        let key = key_path.to_str().unwrap();

        keygen(&key_path).unwrap();
        std::fs::write(&manifest_path, manifest("0.2.0")).unwrap();
        sign(key, &manifest_path, &envelope_path).unwrap();

        let pair = load_key(key).unwrap();
        let public_hex = hex(pair.public_key().as_ref());
        verify(&envelope_path, &[public_hex.as_str()]).unwrap();

        // The public key of a key that never signed the envelope must fail.
        let other_pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let other = Ed25519KeyPair::from_pkcs8(other_pkcs8.as_ref()).unwrap();
        let other_hex = hex(other.public_key().as_ref());
        assert!(verify(&envelope_path, &[other_hex.as_str()]).is_err());

        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn keygen_creates_a_file_that_only_its_owner_reads() {
        use std::os::unix::fs::PermissionsExt;

        let base = temp_dir("mode");
        let key_path = base.join("test.key");

        keygen(&key_path).unwrap();

        let mode = std::fs::metadata(&key_path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the key file has mode {mode:o}");
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn keygen_refuses_a_path_that_is_taken() {
        let base = temp_dir("taken");
        let key_path = base.join("test.key");
        std::fs::write(&key_path, "an earlier key").unwrap();

        let error = keygen(&key_path).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&key_path).unwrap(),
            "an earlier key"
        );
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn keygen_refuses_a_symbolic_link() {
        let base = temp_dir("link");
        let elsewhere = base.join("elsewhere");
        let key_path = base.join("test.key");
        std::os::unix::fs::symlink(&elsewhere, &key_path).unwrap();

        assert!(keygen(&key_path).is_err());
        assert!(
            !elsewhere.exists(),
            "keygen wrote the key through the symbolic link"
        );
        std::fs::remove_dir_all(&base).ok();
    }
}
