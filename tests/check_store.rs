// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the `tools/check-store` script.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const PROGRAM: &str = env!("CARGO_BIN_EXE_brainmaker");

static NEXT_DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let id = NEXT_DIRECTORY_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brainmaker-check-store-{}-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("test directory must be created");
        Self { path }
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Runs the script with its temporary files below `directory`, and asserts
/// that it leaves none of them there.
fn run_check_store(directory: &TestDirectory, old: &Path, new: &Path) -> Output {
    let scratch = directory.path.join("scratch");
    fs::create_dir(&scratch).expect("scratch directory must be created");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tools")
        .join("check-store");
    let output = Command::new(script)
        .args([old, new])
        .env("TMPDIR", &scratch)
        // The script must keep the settings of its caller from both programs.
        .env("BRAINMAKER_CONFIG", directory.path.join("missing"))
        .output()
        .expect("check-store must run");
    let left = fs::read_dir(&scratch)
        .expect("scratch directory must be readable")
        .count();
    assert_eq!(left, 0, "check-store must remove its temporary files");
    output
}

#[test]
fn a_program_that_opens_the_store_of_the_old_one_passes() {
    let directory = TestDirectory::new("same-program");
    let output = run_check_store(&directory, Path::new(PROGRAM), Path::new(PROGRAM));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "stderr: {stderr}");
}

#[test]
fn a_program_that_cannot_open_the_store_is_refused() {
    let directory = TestDirectory::new("failing-program");
    let failing = directory.path.join("failing");
    fs::write(&failing, "#!/bin/sh\nexit 1\n").expect("program must be written");
    fs::set_permissions(&failing, fs::Permissions::from_mode(0o755))
        .expect("program must become executable");
    let output = run_check_store(&directory, Path::new(PROGRAM), &failing);
    assert_eq!(output.status.code(), Some(1), "unexpected exit status");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "check-store: the new program cannot open a store that the old one sealed. \
         Is BRAINMAKER_CONFIG_KEY the key of the last release?\n"
    );
}
