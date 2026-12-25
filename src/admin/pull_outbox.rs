// SPDX-License-Identifier: GPL-3.0-or-later

//! Collects the notes that wait on the server into a directory, stamps
//! their frontmatter, and acknowledges each note that reaches the disk.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize;

use crate::config::Config;
use crate::files::{FileContext, FileError};
use crate::lock;
use crate::outbox;
use crate::remote;

use super::AdminError;
use super::rules::{check_client_id, check_operator, check_time, is_slug};

/// Notes that one page of `pull-outbox` asks for.
const PAGE: u32 = 100;

/// Largest page of notes that the server gives in one answer.
const MAX_SERVER_PAGE: u32 = 200;

/// Notes that one run of `pull-outbox` handles at most.
const MAX_NOTES: usize = 1000;

/// Largest page of notes read: a full page of the largest notes, and the JSON
/// around them.
const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Largest answer to an acknowledgement read.
const MAX_ACK_BYTES: u64 = 64 * 1024;

/// Prefix of the temporary file that `pull-outbox` writes in the target
/// directory before it links the note into place.
const TEMP_PREFIX: &str = ".brainmaker-pull-";

/// One page of `GET {base}/admin/outbox`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NotesPage {
    notes: Vec<WaitingNote>,
}

/// One note that waits for the admin.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitingNote {
    id: String,
    operator: String,
    client_id: String,
    name: String,
    kind: String,
    domain: String,
    flags: Vec<String>,
    sha256: String,
    size_bytes: u64,
    received_at: String,
    body: String,
}

/// The answer to an acknowledgement.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Acked {
    acked: u64,
}

/// What one run of `pull-outbox` did.
#[derive(Debug, Default)]
pub struct Pulled {
    /// Each note on disk now, as the path that holds it.
    pub written: Vec<PathBuf>,
    /// Each note that could not be written, as its id and the reason. It stays
    /// on the server, unacknowledged, for the next run.
    pub failed: Vec<(String, String)>,
    /// Notes that the server marked as collected in this run.
    pub acked: u64,
}

/// Writes each note that waits on the server into `dir`, and acknowledges each
/// note that is on disk.
///
/// A note is never written over a file: a name that holds other bytes gets a
/// number. A name that already holds the same bytes counts as written, so a
/// run that stopped before its acknowledgement repeats safely.
pub fn pull_outbox(config: &Config, dir: &Path, log: &dyn Fn(&str)) -> Result<Pulled, AdminError> {
    pull_outbox_with_page_bytes(config, dir, log, MAX_PAGE_BYTES)
}

/// Writes each note that waits on the server into `dir`, as `pull_outbox`, but
/// reads a page up to `page_bytes` bytes.
fn pull_outbox_with_page_bytes(
    config: &Config,
    dir: &Path,
    log: &dyn Fn(&str),
    page_bytes: u64,
) -> Result<Pulled, AdminError> {
    if !dir.is_dir() {
        return Err(AdminError::NotADirectory {
            path: dir.to_path_buf(),
        });
    }
    let lock_path = config.admin_lock_file();
    let Some(_lock) = lock::acquire(&lock_path, Duration::ZERO)? else {
        return Err(AdminError::Busy { lock: lock_path });
    };
    // A run that was stopped cannot remove its temporary file. The lock means
    // that no other run owns one now.
    remove_leftovers(dir);

    let mut pulled = Pulled::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut acked: BTreeSet<String> = BTreeSet::new();
    let mut failed: BTreeMap<String, String> = BTreeMap::new();
    let mut page_size = PAGE;
    let mut shrunk = false;
    let mut checked_larger = false;
    let mut hidden = false;
    loop {
        let page = match fetch_page(config, page_size, page_bytes) {
            Ok(page) => page,
            Err(AdminError::Remote(remote::RemoteError::TooLarge { .. })) if page_size > 1 => {
                page_size /= 2;
                shrunk = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        if page.is_empty() {
            break;
        }
        let full = page.len() == page_size as usize;
        let fresh: Vec<&WaitingNote> = page
            .iter()
            .filter(|note| !acked.contains(&note.id))
            .collect();
        if fresh.is_empty() {
            return Err(AdminError::OfferedAgain {
                count: page.len(),
                dir: dir.to_path_buf(),
            });
        }
        let mut on_disk = Vec::new();
        for note in fresh {
            seen.insert(note.id.clone());
            match place(note, dir) {
                Ok(path) => {
                    log(&format!(
                        "Wrote {} ({}, {})",
                        path.display(),
                        note.kind,
                        note.domain
                    ));
                    failed.remove(&note.id);
                    pulled.written.push(path);
                    on_disk.push(note.id.clone());
                }
                Err(reason) => {
                    log(&format!(
                        "Cannot write the note {} ({}): {reason}",
                        remote::printable(&note.id),
                        remote::printable(&note.name)
                    ));
                    failed.insert(note.id.clone(), reason);
                }
            }
        }
        if on_disk.is_empty() {
            let larger = page_for_failures(failed.len());
            if full && !shrunk && !checked_larger && larger > page_size {
                page_size = larger;
                checked_larger = true;
                continue;
            }
            // The smaller page cannot grow past these notes, so others can wait
            // behind them.
            hidden = full && shrunk;
            break;
        }
        checked_larger = false;
        flush_dir(dir)?;
        pulled.acked += ack(config, &on_disk)?;
        acked.extend(on_disk);
        if seen.len() >= MAX_NOTES {
            log(&format!(
                "This run stopped after {} notes. More can wait: run the command again.",
                seen.len()
            ));
            break;
        }
        if !shrunk {
            page_size = page_for_failures(failed.len());
        }
    }
    if hidden || failed.len() >= MAX_SERVER_PAGE as usize {
        log(&hiding_line(failed.len()));
    }
    pulled.failed = failed.into_iter().collect();
    Ok(pulled)
}

/// The line that says that `failed` notes stand before notes that this run
/// cannot reach.
fn hiding_line(failed: usize) -> String {
    format!(
        "{failed} note(s) that cannot be written hide the notes behind them. Ask the operators \
         to correct them, or remove them on the server."
    )
}

/// Notes to ask for when `failed` notes still wait: the normal page and the
/// room those failed notes take, up to the largest page that the server gives.
fn page_for_failures(failed: usize) -> u32 {
    let extra = u32::try_from(failed).unwrap_or(MAX_SERVER_PAGE);
    PAGE.saturating_add(extra).min(MAX_SERVER_PAGE)
}

/// Removes every regular file in `dir` whose name starts with
/// [`TEMP_PREFIX`]. Nothing else writes that prefix.
fn remove_leftovers(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX);
        let file = fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_file());
        if ours && file {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn fetch_page(
    config: &Config,
    limit: u32,
    page_bytes: u64,
) -> Result<Vec<WaitingNote>, AdminError> {
    let url = config.admin_outbox_url(limit);
    let body = remote::fetch_admin(config, &url, page_bytes)?;
    let page: NotesPage = remote::parsed(&body, &url, "the expected notes")?;
    Ok(page.notes)
}

fn ack(config: &Config, ids: &[String]) -> Result<u64, AdminError> {
    let url = config.admin_ack_url();
    let body = serde_json::json!({ "ids": ids }).to_string();
    let answer = remote::post_admin(config, &url, &body, MAX_ACK_BYTES)?;
    let acked: Acked = remote::parsed(&answer, &url, "the expected answer")?;
    Ok(acked.acked)
}

/// Checks one note, stamps it, and writes it into `dir`. Returns the path.
///
/// Every value that reaches the file name or the frontmatter is checked again
/// here, whatever the server checked before.
fn place(note: &WaitingNote, dir: &Path) -> Result<PathBuf, String> {
    check_operator(&note.operator).map_err(|e| e.to_string())?;
    check_client_id(&note.client_id).map_err(|e| e.to_string())?;
    outbox::validate_name(&note.name)?;
    check_time(&note.received_at, "received_at").map_err(|e| e.to_string())?;
    if !outbox::KINDS.contains(&note.kind.as_str()) || !is_slug(&note.domain) {
        return Err("the server sent a kind or a domain that no note may carry".to_string());
    }
    if note.size_bytes != note.body.len() as u64 {
        return Err(format!(
            "the text is {} bytes, and the server stored {}",
            note.body.len(),
            note.size_bytes
        ));
    }
    for flag in &note.flags {
        if !is_slug(flag) {
            return Err(format!(
                "the server sent the flag {:?}, which is not a slug",
                remote::printable(flag)
            ));
        }
    }
    let digest = hex(ring::digest::digest(&ring::digest::SHA256, note.body.as_bytes()).as_ref());
    if digest != note.sha256.to_ascii_lowercase() {
        return Err("the text does not match the SHA-256 that the server stored".to_string());
    }

    // The date the server received the note, in its report time zone. The
    // name starts with the operator's own date, so the file name holds two.
    let date = &note.received_at[..10];
    let name = format!("{date}-{}-{}", note.operator, note.name);
    let text = stamp(&note.body, &note.operator, &note.flags)?;
    write_new(dir, &name, text.as_bytes())
}

/// Sets `author` and `review_flags` in the frontmatter from the server's
/// values, whatever the note says.
///
/// Both lines always follow the opening `---`. The lines above a key in any
/// other place belong to the operator, and an open quote there can hide the
/// key inside a value. Every other line of the two keys goes, with the
/// indented and list lines under it, and so does such a line before the first
/// key, which would read as a part of `review_flags`. The note's own line end
/// is kept.
pub fn stamp(body: &str, operator: &str, flags: &[String]) -> Result<String, String> {
    let eol = if body.starts_with("---\r\n") {
        "\r\n"
    } else if body.starts_with("---\n") {
        "\n"
    } else {
        return Err("the note does not start with a --- line".to_string());
    };
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let bare = |line: &str| -> String {
        line.strip_suffix('\n')
            .map_or(line, |l| l.strip_suffix('\r').unwrap_or(l))
            .to_string()
    };
    let close = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, line)| bare(line) == "---")
        .map(|(index, _)| index)
        .ok_or_else(|| "the frontmatter has no closing --- line".to_string())?;
    if lines[1..close]
        .iter()
        .any(|line| outbox::hides_a_line(&bare(line)))
    {
        return Err(
            "the frontmatter holds a line break that is not LF or CRLF, which can hide a key"
                .to_string(),
        );
    }

    let mut out = format!(
        "{}author: {operator}{eol}review_flags: [{}]{eol}",
        lines[0],
        flags.join(", ")
    );
    let mut index = 1 + lines_of_key(&lines[1..close], &bare);
    while index < close {
        let current = bare(lines[index]);
        index += 1;
        if is_key(&current, "author") || is_key(&current, "review_flags") {
            index += lines_of_key(&lines[index..close], &bare);
        } else {
            out.push_str(lines[index - 1]);
        }
    }
    for line in &lines[close..] {
        out.push_str(line);
    }
    Ok(out)
}

/// True when `line` is the key line of `key`: `key:` at column 0, then the
/// end of the line, a space, or a tab.
fn is_key(line: &str, key: &str) -> bool {
    line.strip_prefix(key)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// Counts the lines at the start of `rest` that belong to the key above them:
/// indented lines, list items, and each blank line or comment that more of
/// those follow.
fn lines_of_key(rest: &[&str], bare: &dyn Fn(&str) -> String) -> usize {
    let mut count = 0;
    for (index, line) in rest.iter().enumerate() {
        let line = bare(line);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t'])
            || line == "-"
            || line.starts_with("- ")
            || line.starts_with("-\t")
        {
            count = index + 1;
        } else {
            break;
        }
    }
    count
}

/// Writes `bytes` under `name` in `dir`, never over another file.
///
/// The bytes go to a temporary file first, which is flushed and then
/// hard-linked to the final name, so the name appears whole or not at all. A
/// name that holds other bytes gets `-2`, `-3`, and so on before `.md`. A name
/// that holds the same bytes is the note, written before.
fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let temp = dir.join(format!(
        "{TEMP_PREFIX}{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(format!("cannot write {}: {error}", temp.display()));
    }

    let stem = name.strip_suffix(".md").unwrap_or(name);
    let mut number = 1;
    let result = loop {
        let candidate = if number == 1 {
            dir.join(name)
        } else {
            dir.join(format!("{stem}-{number}.md"))
        };
        match fs::hard_link(&temp, &candidate) {
            Ok(()) => break Ok(candidate),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let same = fs::symlink_metadata(&candidate).is_ok_and(|meta| meta.is_file())
                    && fs::read(&candidate).is_ok_and(|held| held == bytes);
                if same {
                    break Ok(candidate);
                }
                number += 1;
            }
            Err(error) => break Err(format!("cannot write {}: {error}", candidate.display())),
        }
    };
    let _ = fs::remove_file(&temp);
    result
}

/// Makes the names in `dir` survive a power loss. The server gives an
/// acknowledged note to nobody again, so its name must be on the disk first.
#[cfg(unix)]
fn flush_dir(dir: &Path) -> Result<(), FileError> {
    let file = fs::File::open(dir).at("flush", dir)?;
    match file.sync_all() {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::Unsupported | ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error).at("flush", dir),
    }
}

/// Windows cannot open a directory as a file, so there is no directory handle
/// to flush. Checking that the directory is still there keeps the fallible
/// signature across platforms without suppressing `clippy::unnecessary_wraps`.
#[cfg(not(unix))]
fn flush_dir(dir: &Path) -> Result<(), FileError> {
    fs::metadata(dir).at("flush", dir)?;
    Ok(())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Route, Server, temp_dir};

    fn quiet(_: &str) {}

    #[test]
    fn stamp_replaces_both_keys_and_what_the_operator_wrote_under_them() {
        let body = "---\nkind: fact\nauthor: someone\n  - pretends\nreview_flags:\n- none\n\ndomain: damac\n---\n\n# Note\nauthor: in the body stays\n";
        let stamped = stamp(body, "operator-one", &["iban".to_string()]).unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: [iban]\nkind: fact\n\ndomain: damac\n---\n\n# Note\nauthor: in the body stays\n"
        );
    }

    #[test]
    fn stamp_inserts_a_missing_key_after_the_opening_line() {
        let body = "---\r\nkind: fact\r\ndomain: damac\r\n---\r\nBody\r\n";
        let stamped = stamp(body, "operator-one", &[]).unwrap();
        assert_eq!(
            stamped,
            "---\r\nauthor: operator-one\r\nreview_flags: []\r\nkind: fact\r\ndomain: damac\r\n---\r\nBody\r\n"
        );
    }

    #[test]
    fn stamp_puts_both_keys_first() {
        let body = "---\nkind: fact\nreview_flags: []\ndomain: damac\n---\n";
        let stamped = stamp(
            body,
            "operator-one",
            &["iban".into(), "codice-fiscale".into()],
        )
        .unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: [iban, codice-fiscale]\nkind: fact\ndomain: damac\n---\n"
        );
    }

    #[test]
    fn stamp_keeps_both_keys_out_of_a_quoted_value() {
        let body = "---\nkind: fact\ndomain: damac\nx: \"\nauthor: someone\nreview_flags: []\ny: \"\n---\n";
        let stamped = stamp(body, "operator-one", &["iban".to_string()]).unwrap();
        assert!(
            stamped.starts_with("---\nauthor: operator-one\nreview_flags: [iban]\nkind: fact\n"),
            "{stamped}"
        );
        assert_eq!(stamped.matches("author:").count(), 1, "{stamped}");
        assert_eq!(stamped.matches("review_flags:").count(), 1, "{stamped}");
    }

    #[test]
    fn stamp_drops_a_list_that_follows_a_comment() {
        let body = "---\nreview_flags:\n# x\n  - none\nkind: fact\ndomain: damac\n---\n";
        let stamped = stamp(body, "operator-one", &["iban".to_string()]).unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: [iban]\nkind: fact\ndomain: damac\n---\n"
        );
    }

    #[test]
    fn stamp_treats_a_line_of_white_space_as_blank() {
        let body = "---\nauthor: x\n\u{a0}\n- none\n  \nkind: fact\ndomain: damac\n---\n";
        let stamped = stamp(body, "operator-one", &[]).unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: []\n  \nkind: fact\ndomain: damac\n---\n"
        );
    }

    #[test]
    fn stamp_drops_list_items_before_the_first_key() {
        let body = "---\n- none\nkind: fact\ndomain: damac\n---\n";
        let stamped = stamp(body, "operator-one", &["iban".to_string()]).unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: [iban]\nkind: fact\ndomain: damac\n---\n"
        );
    }

    #[test]
    fn stamp_keeps_a_comment_that_belongs_to_no_key() {
        let body = "---\nauthor: x\n# a remark\nkind: fact\ndomain: damac\n---\n";
        let stamped = stamp(body, "operator-one", &[]).unwrap();
        assert_eq!(
            stamped,
            "---\nauthor: operator-one\nreview_flags: []\n# a remark\nkind: fact\ndomain: damac\n---\n"
        );
    }

    #[test]
    fn stamp_refuses_a_line_break_that_only_yaml_sees() {
        for hidden in ['\r', '\u{85}', '\u{2028}', '\u{2029}'] {
            let body =
                format!("---\nkind: fact\ndomain: damac\nx: a{hidden}review_flags: []\n---\n");
            assert!(
                stamp(&body, "operator-one", &["iban".to_string()]).is_err(),
                "{hidden:?}"
            );
        }
        // Below the frontmatter, such a character hides nothing.
        let body = "---\nkind: fact\ndomain: damac\n---\none\rtwo\u{2028}three\n";
        assert!(stamp(body, "operator-one", &[]).is_ok());
    }

    #[test]
    fn stamp_refuses_a_note_without_a_frontmatter() {
        assert!(stamp("# no frontmatter\n", "operator-one", &[]).is_err());
        assert!(stamp("---\nkind: fact\n", "operator-one", &[]).is_err());
    }

    const BODY: &str = "---\nkind: fact\ndomain: damac\nauthor: operator-two\n---\n\n# Lezione\n";

    fn sha(text: &str) -> String {
        hex(ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref())
    }

    fn note(id: &str, name: &str, received_at: &str, flags: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "operator": "operator-one",
            "client_id": "brainmaker-sync-operator-one",
            "name": name,
            "kind": "fact",
            "domain": "damac",
            "flags": flags,
            "sha256": sha(BODY),
            "size_bytes": BODY.len(),
            "received_at": received_at,
            "body": BODY,
        })
    }

    fn page(notes: &[serde_json::Value]) -> String {
        serde_json::json!({ "notes": notes }).to_string()
    }

    fn admin_server(pages: &[String], ack: &str) -> Server {
        let mut outbox = Route::get("/admin/outbox?limit=100", pages[0].clone());
        for next in &pages[1..] {
            outbox = outbox.then(200, next.clone());
        }
        Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
            outbox,
            Route::post("/admin/outbox/ack", ack.to_string()),
        ])
    }

    fn admin_config(server: &Server, tag: &str) -> (PathBuf, Config, PathBuf) {
        let dir = temp_dir(tag);
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        let inbox = dir.join("inbox");
        fs::create_dir_all(&inbox).unwrap();
        (dir, config, inbox)
    }

    #[test]
    fn pull_outbox_writes_each_note_with_two_dates_and_acks_it() {
        let server = admin_server(
            &[
                page(&[
                    note(
                        "n1",
                        "2026-09-29-lezioni-firma.md",
                        "2026-09-30T01:30:00+02:00",
                        &["iban"],
                    ),
                    note(
                        "n2",
                        "2026-09-29-altro.md",
                        "2026-09-29T18:00:00+02:00",
                        &[],
                    ),
                ]),
                page(&[]),
            ],
            r#"{"acked":2}"#,
        );
        let (dir, config, inbox) = admin_config(&server, "admin-pull");

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        let first = inbox.join("2026-09-30-operator-one-2026-09-29-lezioni-firma.md");
        let second = inbox.join("2026-09-29-operator-one-2026-09-29-altro.md");
        assert_eq!(pulled.written, vec![first.clone(), second.clone()]);
        assert_eq!(pulled.failed, Vec::<(String, String)>::new());
        assert_eq!(pulled.acked, 2);
        let text = fs::read_to_string(&first).unwrap();
        assert!(text.contains("\nauthor: operator-one\n"), "{text}");
        assert!(text.contains("\nreview_flags: [iban]\n"), "{text}");
        assert!(!text.contains("operator-two"), "{text}");
        assert!(
            fs::read_to_string(&second)
                .unwrap()
                .contains("review_flags: []")
        );

        let received = server.received();
        let ack = received
            .iter()
            .find(|r| r.path == "/admin/outbox/ack")
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&ack.body).unwrap();
        assert_eq!(body, serde_json::json!({ "ids": ["n1", "n2"] }));
        assert_eq!(ack.header("authorization"), Some("Bearer read-token"));
        assert_eq!(received[0].form("scope").as_deref(), Some("outbox:read"));
        // No temporary file stays behind.
        let names: Vec<String> = fs::read_dir(&inbox)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_outbox_never_replaces_a_file() {
        let server = admin_server(
            &[
                page(&[note(
                    "n1",
                    "2026-09-29-a.md",
                    "2026-09-29T18:00:00+02:00",
                    &[],
                )]),
                page(&[]),
            ],
            r#"{"acked":1}"#,
        );
        let (dir, config, inbox) = admin_config(&server, "admin-numbered");
        let taken = inbox.join("2026-09-29-operator-one-2026-09-29-a.md");
        fs::write(&taken, "someone else's file").unwrap();

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        assert_eq!(
            pulled.written,
            vec![inbox.join("2026-09-29-operator-one-2026-09-29-a-2.md")]
        );
        assert_eq!(fs::read_to_string(&taken).unwrap(), "someone else's file");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn notes_that_fail_do_not_hide_the_notes_behind_them() {
        let bad: Vec<serde_json::Value> = (0..100)
            .map(|index| {
                let mut item = neutral_note(
                    &format!("bad-{index}"),
                    &format!("2026-09-29-bad-{index}.md"),
                    "2026-09-29T18:00:00+02:00",
                );
                item["sha256"] = serde_json::json!("0".repeat(64));
                item
            })
            .collect();
        let good = neutral_note("n1", "2026-09-29-good.md", "2026-09-29T18:00:00+02:00");
        let mut behind = bad.clone();
        behind.push(good);
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
            Route::get("/admin/outbox?limit=100", page(&bad)),
            Route::get("/admin/outbox?limit=200", page(&behind)).then(200, page(&[])),
            Route::post("/admin/outbox/ack", r#"{"acked":1}"#),
        ]);
        let (dir, config, inbox) = admin_config(&server, "admin-notes-behind-failures");

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        let path = inbox.join("2026-09-29-operator-one-2026-09-29-good.md");
        assert_eq!(pulled.written, vec![path]);
        assert_eq!(pulled.acked, 1);
        assert_eq!(pulled.failed.len(), 100);
        let pages: Vec<String> = server
            .received()
            .into_iter()
            .map(|request| request.path)
            .filter(|path| path.starts_with("/admin/outbox?"))
            .collect();
        assert_eq!(pages[0], "/admin/outbox?limit=100");
        assert_eq!(pages[1], "/admin/outbox?limit=200");
        let acked: serde_json::Value = server
            .received()
            .into_iter()
            .find(|request| request.path == "/admin/outbox/ack")
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .unwrap();
        assert_eq!(acked, serde_json::json!({ "ids": ["n1"] }));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_past_the_limit_is_asked_again_with_fewer_notes() {
        let good = neutral_note("n1", "2026-09-29-a.md", "2026-09-29T18:00:00+02:00");
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
            Route::get("/admin/outbox?limit=100", "x".repeat(3000)),
            Route::get("/admin/outbox?limit=50", page(&[good])).then(200, page(&[])),
            Route::post("/admin/outbox/ack", r#"{"acked":1}"#),
        ]);
        let (dir, config, inbox) = admin_config(&server, "admin-page-limit");

        let pulled = pull_outbox_with_page_bytes(&config, &inbox, &quiet, 2000).unwrap();

        let path = inbox.join("2026-09-29-operator-one-2026-09-29-a.md");
        assert_eq!(pulled.written, vec![path]);
        assert_eq!(pulled.failed, Vec::<(String, String)>::new());
        assert_eq!(pulled.acked, 1);
        let paths: Vec<String> = server
            .received()
            .into_iter()
            .map(|request| request.path)
            .filter(|path| path.starts_with("/admin/outbox?"))
            .collect();
        assert_eq!(
            paths[..2],
            ["/admin/outbox?limit=100", "/admin/outbox?limit=50"]
        );
        let acked: serde_json::Value = server
            .received()
            .into_iter()
            .find(|request| request.path == "/admin/outbox/ack")
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .unwrap();
        assert_eq!(acked, serde_json::json!({ "ids": ["n1"] }));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_smaller_page_of_failures_says_that_notes_can_wait_behind_it() {
        let bad: Vec<serde_json::Value> = (0..50)
            .map(|index| {
                let mut item = neutral_note(
                    &format!("bad-{index}"),
                    &format!("2026-09-29-bad-{index}.md"),
                    "2026-09-29T18:00:00+02:00",
                );
                item["sha256"] = serde_json::json!("0".repeat(64));
                item
            })
            .collect();
        // The page of 100 is too large. The page of 50 holds `count` notes, and
        // none of them can be written.
        let hiding = |count: usize, tag: &str| {
            let body = page(&bad[..count]);
            let limit = u64::try_from(body.len()).unwrap();
            let server = Server::start(vec![
                Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
                Route::get("/admin/outbox?limit=100", "x".repeat(body.len() + 1)),
                Route::get("/admin/outbox?limit=50", body),
            ]);
            let (dir, config, inbox) = admin_config(&server, tag);
            let lines = std::cell::RefCell::new(Vec::new());
            let log = |line: &str| lines.borrow_mut().push(line.to_string());

            let pulled = pull_outbox_with_page_bytes(&config, &inbox, &log, limit).unwrap();

            assert_eq!(pulled.failed.len(), count);
            fs::remove_dir_all(&dir).unwrap();
            lines
                .into_inner()
                .into_iter()
                .filter(|line| line.contains("hide the notes behind them"))
                .collect::<Vec<String>>()
        };

        let full = hiding(50, "admin-small-full-page");
        assert_eq!(full.len(), 1, "{full:?}");
        assert!(full[0].starts_with("50 note(s)"), "{full:?}");
        // A page with room left holds every note that waits.
        assert_eq!(hiding(49, "admin-small-open-page"), Vec::<String>::new());
    }

    #[test]
    fn a_note_already_on_disk_counts_as_written() {
        let server = admin_server(
            &[
                page(&[note(
                    "n1",
                    "2026-09-29-a.md",
                    "2026-09-29T18:00:00+02:00",
                    &[],
                )]),
                page(&[]),
            ],
            r#"{"acked":1}"#,
        );
        let (dir, config, inbox) = admin_config(&server, "admin-identical");
        let path = inbox.join("2026-09-29-operator-one-2026-09-29-a.md");
        fs::write(&path, stamp(BODY, "operator-one", &[]).unwrap()).unwrap();

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        assert_eq!(pulled.written, vec![path]);
        assert_eq!(fs::read_dir(&inbox).unwrap().count(), 1);
        assert_eq!(pulled.acked, 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_note_that_cannot_be_written_stays_unacked() {
        // The same length, other bytes: only the digest tells.
        let mut altered = note("n2", "2026-09-29-b.md", "2026-09-29T18:00:00+02:00", &[]);
        altered["body"] = serde_json::json!(BODY.replace("Lezione", "Lezionx"));
        let bad_name = note("n3", "../x.md", "2026-09-29T18:00:00+02:00", &[]);
        let mut short = note("n4", "2026-09-29-d.md", "2026-09-29T18:00:00+02:00", &[]);
        short["size_bytes"] = serde_json::json!(1);
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"read-token"}"#),
            Route::get(
                "/admin/outbox?limit=100",
                page(&[
                    note("n1", "2026-09-29-a.md", "2026-09-29T18:00:00+02:00", &[]),
                    altered.clone(),
                    bad_name.clone(),
                    short.clone(),
                ]),
            ),
            // The failures come back, and bring nothing to disk.
            Route::get("/admin/outbox?limit=103", page(&[altered, bad_name, short])),
            Route::post("/admin/outbox/ack", r#"{"acked":1}"#),
        ]);
        let (dir, config, inbox) = admin_config(&server, "admin-failed");

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        assert_eq!(pulled.written.len(), 1);
        let failed: Vec<&str> = pulled.failed.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(failed, ["n2", "n3", "n4"]);
        assert!(
            pulled.failed[0].1.contains("SHA-256"),
            "{:?}",
            pulled.failed
        );
        assert!(
            pulled.failed[2].1.contains("the server stored 1"),
            "{:?}",
            pulled.failed
        );
        let acks: Vec<serde_json::Value> = server
            .received()
            .iter()
            .filter(|r| r.path == "/admin/outbox/ack")
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect();
        assert_eq!(acks, vec![serde_json::json!({ "ids": ["n1"] })]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_outbox_removes_what_a_stopped_run_left() {
        let server = admin_server(&[page(&[])], r#"{"acked":0}"#);
        let (dir, config, inbox) = admin_config(&server, "admin-leftover");
        fs::write(inbox.join(".brainmaker-pull-42-0"), "half a note").unwrap();
        fs::write(inbox.join(".other"), "not ours").unwrap();

        pull_outbox(&config, &inbox, &quiet).unwrap();

        assert!(!inbox.join(".brainmaker-pull-42-0").exists());
        assert!(inbox.join(".other").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_outbox_refuses_a_directory_that_does_not_exist() {
        let server = admin_server(&[page(&[])], r#"{"acked":0}"#);
        let (dir, config, inbox) = admin_config(&server, "admin-no-dir");
        let missing = inbox.join("absent");

        let error = pull_outbox(&config, &missing, &quiet).unwrap_err();

        assert!(error.to_string().contains("not a directory"), "{error}");
        assert!(server.received().is_empty(), "nothing was asked");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_outbox_waits_for_no_other_admin_run() {
        let server = admin_server(&[page(&[])], r#"{"acked":0}"#);
        let (dir, config, inbox) = admin_config(&server, "admin-lock");
        let held = lock::acquire(&config.admin_lock_file(), Duration::ZERO)
            .unwrap()
            .unwrap();

        let error = pull_outbox(&config, &inbox, &quiet).unwrap_err();

        assert!(
            error.to_string().contains("another admin command"),
            "{error}"
        );
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_credential_without_the_read_scope_gets_a_clear_error() {
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"error":"invalid_scope"}"#).status(400),
        ]);
        let (dir, config, inbox) = admin_config(&server, "admin-scope");

        let error = pull_outbox(&config, &inbox, &quiet).unwrap_err();

        let text = error.to_string();
        assert!(
            text.contains("this credential cannot read the outbox"),
            "{text}"
        );
        assert!(text.contains("outbox:read"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    fn neutral_note(id: &str, name: &str, received_at: &str) -> serde_json::Value {
        let mut item = note(id, name, received_at, &[]);
        item["operator"] = serde_json::json!("operator-one");
        item["client_id"] = serde_json::json!("brainmaker-sync-operator-one");
        item
    }

    #[test]
    fn a_server_that_repeats_a_page_ends_the_run() {
        let n1 = neutral_note("n1", "2026-09-29-a.md", "2026-09-29T18:00:00+02:00");
        let server = admin_server(&[page(&[n1])], r#"{"acked":1}"#);
        let (dir, config, inbox) = admin_config(&server, "admin-repeat-page");

        let error = pull_outbox(&config, &inbox, &quiet).unwrap_err();

        match error {
            AdminError::OfferedAgain {
                count,
                dir: reported,
            } => {
                assert_eq!(count, 1);
                assert_eq!(reported, inbox);
            }
            other => panic!("expected OfferedAgain, got {other:?}"),
        }
        let entries: Vec<PathBuf> = fs::read_dir(&inbox)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(
            entries,
            vec![inbox.join("2026-09-29-operator-one-2026-09-29-a.md")]
        );
        let acks = server
            .received()
            .into_iter()
            .filter(|r| r.path == "/admin/outbox/ack")
            .count();
        assert_eq!(acks, 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_that_repeats_a_note_beside_a_new_one_goes_on() {
        let n1 = neutral_note("n1", "2026-09-29-a.md", "2026-09-29T18:00:00+02:00");
        let n2 = neutral_note("n2", "2026-09-29-b.md", "2026-09-29T18:00:00+02:00");
        let server = admin_server(
            &[page(std::slice::from_ref(&n1)), page(&[n1, n2]), page(&[])],
            r#"{"acked":1}"#,
        );
        let (dir, config, inbox) = admin_config(&server, "admin-repeat-beside-new");

        let pulled = pull_outbox(&config, &inbox, &quiet).unwrap();

        let first = inbox.join("2026-09-29-operator-one-2026-09-29-a.md");
        let second = inbox.join("2026-09-29-operator-one-2026-09-29-b.md");
        assert_eq!(pulled.written, vec![first.clone(), second.clone()]);
        let mut entries: Vec<PathBuf> = fs::read_dir(&inbox)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        assert_eq!(entries, vec![first, second]);
        let acks: Vec<serde_json::Value> = server
            .received()
            .into_iter()
            .filter(|r| r.path == "/admin/outbox/ack")
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect();
        assert_eq!(
            acks,
            vec![
                serde_json::json!({ "ids": ["n1"] }),
                serde_json::json!({ "ids": ["n2"] }),
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn flushing_a_directory_that_is_gone_is_an_error() {
        let dir = temp_dir("admin-flush-dir");
        assert!(flush_dir(&dir).is_ok());

        let missing = dir.join("absent");
        let error = flush_dir(&missing).unwrap_err();
        assert!(error.to_string().contains("cannot flush"), "{error}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
