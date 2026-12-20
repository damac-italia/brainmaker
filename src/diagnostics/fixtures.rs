// SPDX-License-Identifier: GPL-3.0-or-later

//! Test helpers that more than one file of this module uses: a sync outcome,
//! one saved sync line, and a settled note.

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use crate::config::Config;
use crate::sync;

use super::event::Command;
use super::run_log::Run;

pub(super) fn up_to_date(hash: &str) -> sync::Outcome {
    sync::Outcome::UpToDate {
        hash: hash.to_string(),
    }
}

/// Saves one run of `sync` whose content step found `hash` up to date.
pub(super) fn save_a_sync(config: &Config, hash: &str) {
    let mut run = Run::new(Command::Sync);
    run.content(&Ok(up_to_date(hash)));
    run.save(config);
}

/// Writes a note that changed two minutes ago.
pub(super) fn settled_note(config: &Config, name: &str, body: &str) {
    fs::create_dir_all(config.outbox_dir()).unwrap();
    let path = config.outbox_dir().join(name);
    fs::write(&path, body).unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_mins(2))
        .unwrap();
}
