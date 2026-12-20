// SPDX-License-Identifier: GPL-3.0-or-later

//! Values that the tests of several files of this module share.

use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn temp_dir(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "brainmaker-link-{tag}-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&base).unwrap();
    base
}

pub(super) fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

pub(super) fn content_with_skills(root: &Path, names: &[&str]) {
    for name in names {
        write(
            &root
                .join(".claude")
                .join("skills")
                .join(name)
                .join("SKILL.md"),
            "---\nname: x\n---\n",
        );
    }
}
