// SPDX-License-Identifier: GPL-3.0-or-later

//! Test helpers that the tests of more than one command file use.

use std::fs;
use std::io::Write;
use std::time::{Duration, SystemTime};

use crate::config::Config;
use crate::testutil::{Route, Server, Signer, zip_of};

pub(super) const NOTE: &str = "---\nkind: fact\ndomain: damac\n---\n\n# Lezione\n";

pub(super) fn quiet(_: &str) {}

/// Writes a note that changed two minutes ago.
pub(super) fn settled_note(config: &Config, name: &str) {
    fs::create_dir_all(config.outbox_dir()).unwrap();
    let path = config.outbox_dir().join(name);
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(NOTE.as_bytes()).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_mins(2))
        .unwrap();
}

/// The routes of a server that publishes one signed release.
pub(crate) fn release(signer: &Signer) -> Vec<Route> {
    let archive = zip_of(&[("CLAUDE.md", b"# briefing")]);
    let payload = serde_json::json!({
        "hash": "a1b2c3d4",
        "sha256": crate::testutil::sha256_hex(&archive),
        "size_bytes": archive.len(),
    });
    vec![
        Route::get("/content/latest", signer.envelope(&payload.to_string())),
        Route::get("/content/a1b2c3d4.zip", archive),
    ]
}

pub(super) fn paths(server: &Server) -> Vec<String> {
    server.received().into_iter().map(|r| r.path).collect()
}

/// What the lines of the run log say that the runs did, oldest first.
pub(super) fn logged(config: &Config) -> Vec<String> {
    fs::read_to_string(config.run_log_file())
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            line["code"].as_str().unwrap().to_string()
        })
        .collect()
}

/// The routes of a server that names the operator and stores one note.
pub(super) fn outbox_routes() -> Vec<Route> {
    vec![
        Route::token("sync", r#"{"access_token":"s"}"#),
        Route::token("outbox:write", r#"{"access_token":"w"}"#),
        Route::get(
            "/whoami",
            r#"{"client_id":"c","operator":"operator-one","display_name":"O"}"#,
        ),
        Route::post(
            "/outbox/2026-09-30-a.md",
            r#"{"received_at":"2026-09-30T10:00:00+02:00"}"#,
        )
        .status(201),
    ]
}
