// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the `tools/make-manifest` script.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: &str = "0.2.0";
const PLATFORMS: [&str; 5] = [
    "darwin-arm64",
    "darwin-x86_64",
    "linux-arm64",
    "linux-x86_64",
    "windows-x86_64",
];
/// The SHA-256 of the text `linux-arm64` and a line feed.
const LINUX_ARM64_SHA256: &str = "9fc0c955f09651be4176e6e07ced8f04c93bc6514f95007c696c66c10a6e0b37";

static NEXT_DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let id = NEXT_DIRECTORY_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brainmaker-make-manifest-{}-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("test directory must be created");
        Self { path }
    }

    /// Writes one stand-in binary per platform key, with the key as its text.
    fn write_binaries(&self, keys: &[&str]) {
        for key in keys {
            let suffix = if key.starts_with("windows") {
                ".exe"
            } else {
                ""
            };
            self.write_file(&format!("brainmaker-{VERSION}-{key}{suffix}"), key);
        }
    }

    fn write_file(&self, name: &str, text: &str) {
        fs::write(self.path.join(name), format!("{text}\n")).expect("file must be written");
    }

    fn has_manifest(&self) -> bool {
        self.path.join("manifest.json").exists()
    }

    fn manifest(&self) -> serde_json::Value {
        let text =
            fs::read_to_string(self.path.join("manifest.json")).expect("manifest must be readable");
        serde_json::from_str(&text).expect("manifest must be JSON")
    }

    /// Runs the script on this directory with the expected platform keys.
    fn run(&self, keys: &[&str]) -> Output {
        Command::new(script_path())
            .arg(&self.path)
            .arg(VERSION)
            .args(keys)
            .output()
            .expect("make-manifest must run")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tools")
        .join("make-manifest")
}

fn assert_refused(directory: &TestDirectory, output: &Output, expected_lines: &[&str]) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    for expected in expected_lines {
        assert!(
            stderr.lines().any(|line| line == *expected),
            "stderr must hold the line {expected:?}: {stderr}"
        );
    }
    assert!(!directory.has_manifest(), "no manifest must be written");
}

#[test]
fn the_whole_set_gives_a_manifest_with_every_platform() {
    let directory = TestDirectory::new("whole-set");
    directory.write_binaries(&PLATFORMS);
    let output = directory.run(&PLATFORMS);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let manifest = directory.manifest();
    assert_eq!(manifest["version"], VERSION);
    let platforms = manifest["platforms"]
        .as_object()
        .expect("platforms must be an object");
    assert_eq!(platforms.len(), PLATFORMS.len());
    for key in PLATFORMS {
        assert!(platforms.contains_key(key), "missing {key}");
    }
    assert_eq!(platforms["linux-arm64"]["sha256"], LINUX_ARM64_SHA256);
}

#[test]
fn a_missing_platform_is_refused_and_leaves_no_manifest() {
    let directory = TestDirectory::new("missing");
    directory.write_binaries(&["darwin-arm64", "darwin-x86_64", "linux-x86_64"]);
    let output = directory.run(&PLATFORMS);
    assert_refused(
        &directory,
        &output,
        &[
            "error: missing platform: linux-arm64",
            "error: missing platform: windows-x86_64",
        ],
    );
}

#[test]
fn an_unexpected_platform_is_refused() {
    let directory = TestDirectory::new("unexpected");
    directory.write_binaries(&PLATFORMS);
    directory.write_binaries(&["freebsd-x86_64"]);
    let output = directory.run(&PLATFORMS);
    assert_refused(
        &directory,
        &output,
        &["error: unexpected platform: freebsd-x86_64"],
    );
}

#[test]
fn two_files_for_one_platform_are_refused() {
    let directory = TestDirectory::new("two-files");
    directory.write_binaries(&PLATFORMS);
    directory.write_file(&format!("brainmaker-{VERSION}-windows-x86_64"), "second");
    for keys in [&[][..], &PLATFORMS[..]] {
        let output = directory.run(keys);
        assert_refused(
            &directory,
            &output,
            &["error: two files give the platform windows-x86_64"],
        );
    }
}

#[test]
fn one_binary_is_enough_without_a_list_of_platforms() {
    let directory = TestDirectory::new("no-list");
    directory.write_binaries(&["linux-arm64"]);
    let output = directory.run(&[]);
    assert_eq!(output.status.code(), Some(0), "unexpected exit status");
    let manifest = directory.manifest();
    assert_eq!(
        manifest["platforms"],
        serde_json::json!({ "linux-arm64": { "sha256": LINUX_ARM64_SHA256 } })
    );
}

#[test]
fn a_wrong_argument_count_prints_usage_and_exits_with_status_two() {
    for arguments in [&[][..], &["dist"][..]] {
        let output = Command::new(script_path())
            .args(arguments)
            .output()
            .expect("make-manifest must run");
        assert_eq!(output.status.code(), Some(2), "unexpected exit status");
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("usage: "));
    }
}
