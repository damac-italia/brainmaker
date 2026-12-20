// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for the `tools/release-notes` script.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let id = NEXT_DIRECTORY_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brainmaker-release-notes-{}-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("test directory must be created");
        Self { path }
    }

    fn write_changelog(&self, text: &str) -> PathBuf {
        let path = self.path.join("CHANGELOG.md");
        fs::write(&path, text).expect("changelog must be written");
        path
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
        .join("release-notes")
}

fn run_release_notes(args: &[&str], changelog: &Path) -> Output {
    Command::new(script_path())
        .args(args)
        .env("CHANGELOG_PATH", changelog)
        .output()
        .expect("release-notes must run")
}

fn assert_refused(output: &Output, status: i32) {
    assert_eq!(output.status.code(), Some(status), "unexpected exit status");
    assert!(output.stdout.is_empty(), "standard output must be empty");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("release-notes: "),
        "unexpected stderr: {stderr}"
    );
    assert_eq!(
        stderr.lines().count(),
        1,
        "stderr must be one line: {stderr}"
    );
    assert!(stderr.ends_with('\n'), "stderr must end with a newline");
}

fn assert_prints(output: &Output, expected: &str) {
    assert_eq!(output.status.code(), Some(0), "unexpected exit status");
    assert_eq!(
        output.stdout.as_slice(),
        expected.as_bytes(),
        "unexpected standard output"
    );
    assert!(
        output.stderr.is_empty(),
        "standard error must be empty: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn wrong_argument_count_prints_usage_and_exits_with_status_two() {
    let directory = TestDirectory::new("usage");
    let changelog = directory.write_changelog("");
    let no_arguments: &[&str] = &[];
    let two_arguments: &[&str] = &["0.1.1", "extra"];
    for arguments in [no_arguments, two_arguments] {
        let output = run_release_notes(arguments, &changelog);
        assert_refused(&output, 2);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("usage: "),
            "stderr must contain a usage line: {stderr}"
        );
    }
}

#[test]
fn invalid_version_is_refused_with_status_one() {
    let directory = TestDirectory::new("invalid-version");
    let changelog = directory.write_changelog("");
    let long_version = "a".repeat(65);
    for version in ["", "bad!", "0.1.1/next", "1.0\nx", long_version.as_str()] {
        let output = run_release_notes(&[version], &changelog);
        assert_refused(&output, 1);
    }
}

#[test]
fn missing_changelog_is_refused_with_status_one() {
    let directory = TestDirectory::new("missing-changelog");
    let changelog = directory.path.join("missing.md");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_refused(&output, 1);
}

#[test]
fn version_without_a_section_is_refused_with_status_one() {
    let directory = TestDirectory::new("no-section");
    let changelog = directory.write_changelog("## 0.1.0 (2025-01-01)\nold\n");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_refused(&output, 1);
}

#[test]
fn section_with_no_text_is_refused_with_status_one() {
    let directory = TestDirectory::new("empty-section");
    for text in [
        "## 0.1.1 (2026-01-01)\n",
        "## 0.1.1 (2026-01-01)\n\n\n",
        "## 0.1.1 (2026-01-01)\n\n## 0.1.0 (2025-01-01)\nold\n",
    ] {
        let changelog = directory.write_changelog(text);
        let output = run_release_notes(&["0.1.1"], &changelog);
        assert_refused(&output, 1);
    }
}

#[test]
fn two_sections_for_one_version_are_refused_with_status_one() {
    let directory = TestDirectory::new("two-sections");
    let changelog = directory.write_changelog(
        "## 0.1.1 (2026-01-01)\nfirst\n## 0.1.0 (2025-01-01)\nold\n## 0.1.1 (2026-01-02)\nsecond\n",
    );
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_refused(&output, 1);
}

#[test]
fn prints_lines_after_heading_until_next_heading() {
    let directory = TestDirectory::new("prints-section");
    let changelog = directory.write_changelog(
        "## 0.1.2 (2026-02-01)\n\n- first\n\n### Fixed\n- second\n\n## 0.1.1 (2026-01-01)\nold\n",
    );
    let output = run_release_notes(&["0.1.2"], &changelog);
    assert_prints(&output, "- first\n\n### Fixed\n- second\n");
}

#[test]
fn prints_section_to_end_of_file_without_next_heading() {
    let directory = TestDirectory::new("eof-section");
    let changelog = directory.write_changelog("## 0.1.1 (2026-01-01)\n- last line\n\n\n");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_prints(&output, "- last line\n");
}

#[test]
fn drops_empty_lines_at_the_start_and_the_end() {
    let directory = TestDirectory::new("drop-empty-lines");
    let changelog = directory.write_changelog(
        "## 0.1.1 (2026-01-01)\n\n\n- note\n\n- other\n\n\n## 0.1.0 (2025-01-01)\nold\n",
    );
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_prints(&output, "- note\n\n- other\n");
}

#[test]
fn heading_without_a_date_is_accepted() {
    let directory = TestDirectory::new("no-date");
    let changelog = directory.write_changelog("## 0.1.1\n- note\n## 0.1.0 (2025-01-01)\nold\n");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_prints(&output, "- note\n");
}

#[test]
fn version_is_compared_as_a_literal_string() {
    let directory = TestDirectory::new("literal-version");
    let changelog =
        directory.write_changelog("## 0.1.10 (2026-01-01)\nten\n## 0x1x1 (2026-01-01)\nwild\n");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_refused(&output, 1);
    let output = run_release_notes(&["0.1.10"], &changelog);
    assert_prints(&output, "ten\n");
}

#[test]
fn prerelease_heading_is_another_version() {
    let directory = TestDirectory::new("prerelease");
    let changelog = directory
        .write_changelog("## 0.1.1-rc1 (2026-01-01)\n- candidate\n## 0.1.0 (2025-01-01)\nold\n");
    let output = run_release_notes(&["0.1.1"], &changelog);
    assert_refused(&output, 1);
    let output = run_release_notes(&["0.1.1-rc1"], &changelog);
    assert_prints(&output, "- candidate\n");
}

#[test]
fn unreleased_is_refused_as_a_version() {
    let directory = TestDirectory::new("unreleased");
    let changelog = directory.write_changelog("## Unreleased\n- pending\n");
    let output = run_release_notes(&["Unreleased"], &changelog);
    assert_refused(&output, 1);
}

#[test]
fn valid_version_characters_are_matched_literally() {
    let directory = TestDirectory::new("version-characters");
    let changelog = directory.write_changelog("## 1.0+build-2 (2026-01-01)\n- plus\n");
    let output = run_release_notes(&["1.0+build-2"], &changelog);
    assert_prints(&output, "- plus\n");
}

#[test]
fn version_of_sixty_four_characters_is_accepted() {
    let directory = TestDirectory::new("long-version");
    let version = "a".repeat(64);
    let changelog = directory.write_changelog(&format!("## {version}\n- longest\n"));
    let output = run_release_notes(&[version.as_str()], &changelog);
    assert_prints(&output, "- longest\n");
}
