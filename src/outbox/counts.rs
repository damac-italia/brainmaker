// SPDX-License-Identifier: GPL-3.0-or-later

//! The counts and report headers: how many notes wait, how many were
//! rejected, how many were sent, and what content/latest reports.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::config::Config;

/// Name of the header that reports the platform.
pub const HEADER_PLATFORM: &str = "Brainmaker-Platform";

/// Name of the header that reports the installed content.
pub const HEADER_CONTENT: &str = "Brainmaker-Content";

/// Name of the header that reports the notes waiting.
pub const HEADER_OUTBOX: &str = "Brainmaker-Outbox";

/// How many notes wait, and how many were rejected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub waiting: usize,
    pub rejected: usize,
}

/// Counts the notes from the files alone, with no request.
pub fn counts(config: &Config) -> Counts {
    counts_in(&config.outbox_dir(), &config.rejected_dir())
}

/// Counts the notes in an outbox and in its rejected directory. `uninstall`
/// calls this, because it holds a layout and no settings.
pub fn counts_in(outbox: &Path, rejected: &Path) -> Counts {
    Counts {
        waiting: notes_in(outbox).len(),
        rejected: notes_in(rejected).len(),
    }
}

/// The `.md` entries directly in `dir` that are not directories and whose
/// names do not start with a dot, sorted by name. A missing directory holds
/// none.
pub(super) fn notes_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            if name.starts_with('.') || name.strip_suffix(".md").is_none() {
                return None;
            }
            // symlink_metadata, so a link to a directory is still a note
            // candidate, and push refuses it.
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            if meta.is_dir() {
                return None;
            }
            Some((name, entry.path()))
        })
        .collect();
    found.sort();
    found
}

/// The notes in `rejected/` with their paths, the one that changed last first.
/// The reason files beside them are not notes.
pub fn rejected_notes(config: &Config) -> Vec<(String, PathBuf)> {
    let mut notes: Vec<_> = notes_in(&config.rejected_dir())
        .into_iter()
        .map(|(name, path)| {
            // The time of a link itself, never of the file it names.
            let modified = fs::symlink_metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(UNIX_EPOCH);
            (modified, name, path)
        })
        .collect();
    notes.sort();
    notes
        .into_iter()
        .rev()
        .map(|(_, name, path)| (name, path))
        .collect()
}

/// How many entries directly in the outbox push does not read as a note: a
/// file with a name that does not end in `.md`, or a directory other than
/// `sent/` and `rejected/`. The count stops at `limit`.
///
/// Push never sends such an entry and never rejects it, so nothing else says
/// that it is there. A note in a directory is never sent either, and the
/// directory counts as one entry. An entry with a name that starts with a dot
/// does not count, because the system writes such files beside the notes.
pub fn ignored_count(config: &Config, limit: usize) -> usize {
    let Ok(entries) = fs::read_dir(config.outbox_dir()) else {
        return 0;
    };
    let own = [config.sent_dir(), config.rejected_dir()];
    let mut count = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_str();
        if name.is_some_and(|name| name.starts_with('.')) {
            continue;
        }
        // symlink_metadata, as in notes_in: a link is not followed, and a
        // link with a note name is a note that push refuses.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let ours = meta.is_dir() && own.contains(&entry.path());
        let note = !meta.is_dir() && name.is_some_and(|name| name.strip_suffix(".md").is_some());
        if ours || note {
            continue;
        }
        count += 1;
        if count >= limit {
            return limit;
        }
    }
    count
}

/// How many notes `sent/` holds, over all of its month directories, counted
/// from the files alone. The count stops at `limit`.
pub fn sent_count(config: &Config, limit: usize) -> usize {
    let Ok(months) = fs::read_dir(config.sent_dir()) else {
        return 0;
    };
    let mut count = 0;
    for month in months.flatten() {
        count += notes_in(&month.path()).len();
        if count >= limit {
            return limit;
        }
    }
    count
}

/// The headers in which `content/latest` reports this client: its platform,
/// its installed content, and the notes waiting on it.
pub fn report_headers(config: &Config) -> Vec<(&'static str, String)> {
    let installed = crate::state::read(&config.state_file())
        .filter(|_| config.content_dir().is_dir())
        .map_or_else(|| "none".to_string(), |state| state.hash);
    vec![
        (HEADER_PLATFORM, crate::selfupdate::platform_key()),
        (HEADER_CONTENT, installed),
        (HEADER_OUTBOX, counts(config).waiting.to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::outbox::fixtures::{NOTE, old, write_note};
    use crate::testutil::temp_dir;

    #[test]
    fn an_entry_that_push_does_not_read_as_a_note_is_counted_as_ignored() {
        let dir = temp_dir("outbox-ignored");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        // No outbox at all holds nothing.
        assert_eq!(ignored_count(&config, 100), 0);

        // What push reads, or writes, is not ignored: a note, a note that it
        // will reject for its name, and its own two directories.
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());
        write_note(&config, "Not A Note Name.md", NOTE.as_bytes(), old());
        fs::create_dir_all(config.sent_dir().join("2026-09")).unwrap();
        fs::create_dir_all(config.rejected_dir()).unwrap();
        fs::write(config.rejected_dir().join("x.md.reason.txt"), "why").unwrap();
        // Nor is a file that the system writes beside the notes.
        write_note(&config, ".DS_Store", b"\0", old());
        assert_eq!(ignored_count(&config, 100), 0);
        assert_eq!(counts(&config).waiting, 2);

        // Push reads none of these, and rejects none of them.
        write_note(&config, "2026-09-30-b.txt", NOTE.as_bytes(), old());
        write_note(&config, "2026-09-30-c.MD", NOTE.as_bytes(), old());
        write_note(&config, "2026-09-30-d.md.tmp", NOTE.as_bytes(), old());
        let folder = config.outbox_dir().join("2026-09");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("2026-09-30-e.md"), NOTE).unwrap();
        fs::write(folder.join("2026-09-30-f.md"), NOTE).unwrap();
        // A directory with a note name is a directory.
        fs::create_dir_all(config.outbox_dir().join("2026-09-30-g.md")).unwrap();
        assert_eq!(ignored_count(&config, 100), 5);
        // The notes that wait are the same two.
        assert_eq!(counts(&config).waiting, 2);
        // The count stops at its limit.
        assert_eq!(ignored_count(&config, 3), 3);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_headers_report_the_platform_the_content_and_the_notes() {
        let dir = temp_dir("outbox-headers");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        let headers = report_headers(&config);
        assert_eq!(
            headers[0],
            (HEADER_PLATFORM, crate::selfupdate::platform_key())
        );
        assert_eq!(headers[1], (HEADER_CONTENT, "none".to_string()));
        assert_eq!(headers[2], (HEADER_OUTBOX, "0".to_string()));

        crate::state::write(&config.state_file(), &crate::state::State::new("a377aa94")).unwrap();
        fs::create_dir_all(config.content_dir()).unwrap();
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());
        let headers = report_headers(&config);
        assert_eq!(headers[1], (HEADER_CONTENT, "a377aa94".to_string()));
        assert_eq!(headers[2], (HEADER_OUTBOX, "1".to_string()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejected_notes_are_newest_first_without_reason_files_or_directories() {
        let dir = temp_dir("outbox-rejected-order");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        assert!(
            rejected_notes(&config).is_empty(),
            "a missing rejected directory holds none"
        );

        fs::create_dir_all(config.rejected_dir()).unwrap();
        let write = |name: &str, seconds: u64| {
            let path = config.rejected_dir().join(name);
            fs::write(&path, "note").unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
            path
        };
        let older = write("2026-01-01-z.md", 100);
        let newest = write("2026-01-01-m.md", 300);
        let newer = write("2026-01-01-a.md", 200);
        fs::write(
            config.rejected_dir().join("2026-01-01-n.md.reason.txt"),
            "why",
        )
        .unwrap();
        fs::create_dir_all(config.rejected_dir().join("2026-01-01-dir.md")).unwrap();

        assert_eq!(
            rejected_notes(&config),
            vec![
                ("2026-01-01-m.md".to_string(), newest),
                ("2026-01-01-a.md".to_string(), newer),
                ("2026-01-01-z.md".to_string(), older),
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
