// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared test helpers for the outbox module.

use std::fs::{self, File};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::config::Config;
use crate::testutil::{Server, temp_dir};

pub(super) const NOTE: &str =
    "---\nkind: fact\ndomain: damac\nauthor: operator-one\n---\n\n# Lezione\n";

/// Writes a note that changed `age` ago.
pub(super) fn write_note(config: &Config, name: &str, body: &[u8], age: Duration) -> PathBuf {
    fs::create_dir_all(config.outbox_dir()).unwrap();
    let path = config.outbox_dir().join(name);
    fs::write(&path, body).unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
    path
}

pub(super) fn old() -> Duration {
    Duration::from_mins(2)
}

pub(super) fn config_for(server: &Server, tag: &str) -> (PathBuf, Config) {
    let dir = temp_dir(tag);
    let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
    (dir, config)
}
