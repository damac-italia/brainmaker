// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for tools/retry-release.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

// The stand-in returns the tab-separated fields requested with gh api --jq.
const GH: &str = r#"#!/bin/sh
set -eu
run=repos/example/project/actions/runs/42
attempt=$(wc -l < posts)
attempt=$((attempt + 1))
case "$2" in
    "$run")
        result=failure
        case "$SCENARIO" in
            recovered)
                if [ "$attempt" -eq 2 ]; then
                    if [ ! -f stale ]; then
                        touch stale
                        attempt=1
                    elif [ ! -f queued ]; then
                        touch queued
                        printf '2\tqueued\t-\n'
                        exit 0
                    else
                        result=success
                    fi
                fi ;;
            cancelled|success) result=$SCENARIO ;;
        esac
        printf '%s\tcompleted\t%s\n' "$attempt" "$result" ;;
    "$run/attempts/$attempt/jobs")
        printf 'success\tfalse\tfalse\nskipped\ttrue\ttrue\n'
        case "$SCENARIO" in
            error) exit 1 ;;
            failure) printf 'failure\tfalse\tfalse\n' ;;
            assigned) printf 'cancelled\tfalse\ttrue\ncancelled\ttrue\tfalse\n' ;;
            *)
                printf 'cancelled\ttrue\ttrue\n'
                case "$SCENARIO" in
                    mixed) printf 'failure\tfalse\tfalse\n' ;;
                    timeout) printf 'timed_out\tfalse\tfalse\n' ;;
                esac ;;
        esac ;;
    --method)
        [ "$3" = POST ] && [ "$4" = "$run/rerun-failed-jobs" ] || exit 2
        echo retry >> posts ;;
    *) exit 2 ;;
esac
"#;

fn check(scenario: &str, retries: usize, code: i32, reason: &str) {
    let dir = std::env::temp_dir().join(format!(
        "brainmaker-retry-{}-{scenario}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    for (name, body) in [("gh", GH), ("sleep", "#!/bin/sh\nexit 0\n")] {
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(dir.join("posts"), "").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tools")
        .join("retry-release");
    let output = Command::new(script)
        .current_dir(&dir)
        .env("SCENARIO", scenario)
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .args(["example/project", "42"])
        .output()
        .unwrap();
    let posts = fs::read_to_string(dir.join("posts")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert_eq!(posts, "retry\n".repeat(retries));
    let message = if code == 0 {
        output.stdout
    } else {
        output.stderr
    };
    assert!(
        String::from_utf8_lossy(&message).contains(reason),
        "{scenario}"
    );
}

#[test]
fn waits_for_a_new_completed_attempt() {
    check("recovered", 1, 0, "attempt 2 succeeded");
}

#[test]
fn stops_after_five_retries() {
    check("missing", 5, 1, "five retries");
}

#[test]
fn leaves_other_failures_and_terminal_runs_alone() {
    check("failure", 0, 1, "job ended with failure");
    check("mixed", 0, 1, "job ended with failure");
    check("timeout", 0, 1, "job ended with timed_out");
    check("assigned", 0, 1, "no cancelled job");
    check("cancelled", 0, 1, "run ended with cancelled");
    check("success", 0, 0, "attempt 1 succeeded");
    check("error", 0, 1, "could not read the jobs");
}
