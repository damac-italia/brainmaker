// SPDX-License-Identifier: GPL-3.0-or-later

//! `status --json` of the real program: what goes to each stream, and the exit
//! code. The unit tests of `commands::status` cover the fields.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A port that refuses a connection. It lies below the range of free ports.
const CLOSED: &str = "http://127.0.0.1:1";

/// The folders of the test: a home directory, and a root beside it.
struct Machine {
    dir: PathBuf,
}

impl Machine {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "brainmaker-status-json-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("home")).unwrap();
        Self { dir }
    }

    /// `status --json` with `args`, without a setting of this machine.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brainmaker"));
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("BRAINMAKER_") || name.starts_with("SWETSI_") {
                command.env_remove(&key);
            }
        }
        let home = self.dir.join("home");
        command
            .args(["status", "--json"])
            .args(args)
            .arg("--dir")
            .arg(self.dir.join("root"))
            .current_dir(&home)
            .env("HOME", &home)
            .env("USERPROFILE", &home);
        command
    }

    fn status_json(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("the program runs")
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The one document on standard output, after the checks that every run of
/// `status --json` passes.
fn document(output: &Output) -> (String, serde_json::Value) {
    let stdout = String::from_utf8(output.stdout.clone()).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "standard error: {stderr}");
    assert!(stdout.ends_with('\n'), "{stdout}");
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["schema"], 1);
    assert_eq!(document["content"]["state"], "cannot_check");
    (stdout, document)
}

#[test]
fn status_json_prints_one_document() {
    let machine = Machine::new();

    let output = machine.status_json(&["--quiet", "--url", CLOSED]);
    let (text, json) = document(&output);
    for part in [CLOSED, "127.0.0.1", "http:"] {
        assert!(!text.contains(part), "{part:?} is in {text}");
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.is_empty(), "standard error: {stderr}");
    assert_eq!(json["settings"]["source"], "environment");
    assert!(matches!(
        json["key_class"].as_str(),
        Some("release" | "development")
    ));
    assert!(
        !machine.dir.join("root").exists(),
        "status writes to the disk"
    );

    // The reasons of the real failures name the address, and only the flag
    // lets them in.
    let output = machine.status_json(&["--endpoints", "--url", CLOSED]);
    let (_, json) = document(&output);
    assert_eq!(json["api_base"], CLOSED);
    for reason in [
        &json["content"]["state_reason"],
        &json["software"]["update_reason"],
    ] {
        assert!(reason.as_str().unwrap().contains(CLOSED), "{reason}");
    }

    // A run that imports a file says so on the other stream.
    let file = machine.dir.join("given.env");
    fs::write(&file, format!("BRAINMAKER_API_BASE={CLOSED}\n")).unwrap();
    let path = file.display().to_string();
    let output = machine.status_json(&["--config", &path]);
    let (text, json) = document(&output);
    assert!(!text.contains("127.0.0.1"), "{text}");
    assert_eq!(json["settings"]["source"], "imported");
    assert_eq!(json["settings"]["imported_from"], path);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = format!("Imported the configuration from {path}");
    assert!(stderr.lines().any(|shown| shown == line), "{stderr}");
}

/// Linux only: no other system has a device where every write fails.
#[cfg(target_os = "linux")]
#[test]
fn a_document_that_status_cannot_write_is_an_error() {
    let machine = Machine::new();
    let full = fs::File::options().write(true).open("/dev/full").unwrap();
    let output = machine
        .command(&["--url", CLOSED])
        .stdout(full)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("error: cannot write to standard output"),
        "{stderr}"
    );
}
