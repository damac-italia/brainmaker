// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(target_os = "linux")]

//! A failed write to standard output or standard error never ends the run
//! early, and a document that cannot be written still exits 1.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A port that refuses a connection. It lies below the range of free ports.
const CLOSED: &str = "http://127.0.0.1:1";

/// The folders of one case, which nothing else uses.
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
            "brainmaker-output-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("home")).unwrap();
        fs::create_dir_all(dir.join("root")).unwrap();
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    /// A command with a temporary home and no setting from this machine.
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brainmaker"));
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("BRAINMAKER_") || name.starts_with("SWETSI_") {
                command.env_remove(&key);
            }
        }
        let home = self.dir.join("home");
        command
            .current_dir(&home)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .stdin(Stdio::null());
        command
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The device where every write fails with "no space left".
fn full() -> Stdio {
    Stdio::from(
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap(),
    )
}

/// A panic exits 101 in a test build, and its text names the panic.
fn assert_no_panic(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_ne!(
        output.status.code(),
        Some(101),
        "the program panicked: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "standard error: {stderr}");
}

#[test]
fn status_goes_on_when_its_lines_cannot_be_written() {
    let machine = Machine::new();
    let output = machine
        .command()
        .args(["status", "--url", CLOSED])
        .arg("--dir")
        .arg(machine.root())
        .stdout(full())
        .output()
        .unwrap();
    assert_no_panic(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "standard error: {stderr}");
}

#[test]
fn status_ends_quietly_when_its_reader_is_gone() {
    let machine = Machine::new();
    let mut child = machine
        .command()
        .args(["status", "--url", CLOSED])
        .arg("--dir")
        .arg(machine.root())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Close the read end before the program writes its first line.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_no_panic(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "standard error: {stderr}");
    assert!(output.stderr.is_empty(), "standard error: {stderr}");
}

#[test]
fn a_failed_sync_keeps_its_exit_code_when_no_stream_can_be_written() {
    let machine = Machine::new();
    let output = machine
        .command()
        .args(["sync", "--url", CLOSED])
        .arg("--dir")
        .arg(machine.root())
        .stdout(full())
        .stderr(full())
        .output()
        .unwrap();
    assert_no_panic(&output);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_document_that_cannot_be_written_is_an_error() {
    let run = |args: &[&str]| {
        let machine = Machine::new();
        let output = machine
            .command()
            .args(args)
            .arg("--dir")
            .arg(machine.root())
            .stdout(full())
            .output()
            .unwrap();
        assert_no_panic(&output);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "standard error: {stderr}");
        assert!(
            stderr.contains("error: cannot write to standard output"),
            "standard error: {stderr}"
        );
    };
    run(&["--version"]);
    run(&["session-context", "--url", CLOSED]);
}

#[test]
fn an_argument_that_is_no_unicode_is_an_error() {
    let machine = Machine::new();
    let output = machine
        .command()
        .arg(OsStr::from_bytes(&[0xff]))
        .output()
        .unwrap();
    assert_no_panic(&output);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().any(|line| line.starts_with("error: ")),
        "standard error: {stderr}"
    );
}
