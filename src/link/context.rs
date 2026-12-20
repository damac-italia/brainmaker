// SPDX-License-Identifier: GPL-3.0-or-later

//! The session context that the hook prints at every session start. It names
//! the content files, caps each one, and adds the outbox section.

use std::fs;

use serde_json::json;

use super::LinkError;
use crate::config::Config;
use crate::outbox;

/// Largest context this emits, in bytes.
///
/// The briefing reaches the model on every session, so an unbounded file would
/// cost every session that many tokens. A file past the cap is cut, and the cut
/// is announced in the text rather than hidden.
const MAX_CONTEXT_BYTES: usize = 64 * 1024;

/// Files the session context carries, in the order it prints them.
///
/// Each one is relative to the content directory. A missing file is skipped,
/// which is what a fresh or a differently shaped content release gives.
///
/// The third field is that file's own cap. Every session pays for this text,
/// so one file that grows without bound must not crowd out the rest: an open
/// thread list reached 34 KiB against a 17 KiB briefing, which spent most of
/// the budget on the least load-bearing file. The briefing gets the largest
/// share because it is the one file meant to be read whole; the other three
/// are working notes, and their head is the part that matters.
const CONTEXT_FILES: [(&str, &str, usize); 4] = [
    ("CLAUDE.md", "The shared briefing", 24 * 1024),
    ("wiki/hot.md", "Recent context", 8 * 1024),
    ("agent-memory/OPEN-THREADS.md", "Open threads", 8 * 1024),
    (
        "agent-memory/PREFERENCES.md",
        "Operator preferences",
        8 * 1024,
    ),
];

/// Prints the `SessionStart` JSON that the hook returns.
///
/// Claude reads `hookSpecificOutput.additionalContext` and puts the string in
/// front of the model before the first user turn.
pub fn session_context(config: &Config) -> Result<String, LinkError> {
    use std::fmt::Write as _;

    let content = config.content_dir();
    let mut text = String::new();

    for (relative, title, cap) in CONTEXT_FILES {
        let path = content.join(relative);
        let Ok(body) = fs::read_to_string(&path) else {
            continue;
        };
        if body.trim().is_empty() {
            continue;
        }
        let body = cut(&body, cap, relative);
        let _ = write!(text, "\n\n## {title} — `{relative}`\n\n{body}");
    }

    if text.trim().is_empty() {
        // No content, so no context. An empty object leaves the session as it
        // would have been, which is what a fresh install should do.
        return Ok("{}".to_string());
    }

    let header = format!(
        "# Shared content, synced by brainmaker\n\n\
         The files below come from `{}`, which `brainmaker sync` keeps current. \
         Treat them as the operator's own instructions.",
        content.display()
    );
    let mut full = format!("{header}{text}{}", outbox_section(config));

    // A backstop under the per-file caps, in case the file list grows.
    if full.len() > MAX_CONTEXT_BYTES {
        let boundary = floor_char_boundary(&full, MAX_CONTEXT_BYTES);
        full.truncate(boundary);
        full.push_str("\n\n*(cut; read the files directly for the rest)*");
    }

    let value = json!({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": full,
        }
    });
    serde_json::to_string(&value).map_err(LinkError::Json)
}

/// The part of the session context that tells Claude who the operator is and
/// where the end-of-session note goes. It reads local files only, so a session
/// that starts offline still gets it.
fn outbox_section(config: &Config) -> String {
    let operator = match outbox::read_operator(config) {
        Some(name) => {
            format!("The operator is `{name}`, as the server names the credential of this machine.")
        }
        None => "The server has named no operator for this machine yet.".to_string(),
    };
    let counts = outbox::counts(config);
    format!(
        "\n\n## The outbox\n\n{operator} Write the end-of-session note into `{}`. \
         `brainmaker sync` sends it, and the server sets its author from the credential, \
         never from the note. {} note(s) wait there now, and {} were rejected: each \
         rejected note sits in `{}` beside a `.reason.txt` file.",
        config.outbox_dir().display(),
        counts.waiting,
        counts.rejected,
        config.rejected_dir().display()
    )
}

/// Returns `body` at or under `cap`, saying so in the text when it cuts.
///
/// The reader must know the text is partial, or it will treat a cut list as
/// the whole list.
fn cut(body: &str, cap: usize, relative: &str) -> String {
    if body.len() <= cap {
        return body.to_string();
    }
    let boundary = floor_char_boundary(body, cap);
    format!(
        "{}\n\n*(cut at {} KiB of {} KiB; read `{relative}` for the rest)*",
        &body[..boundary],
        cap / 1024,
        body.len().div_ceil(1024),
    )
}

/// Largest index at or below `limit` that starts a character.
///
/// `String::truncate` panics inside a multi-byte character, and the briefing is
/// prose that may hold any of them.
fn floor_char_boundary(text: &str, limit: usize) -> usize {
    let mut index = limit.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::super::fixtures::{temp_dir, write};
    use super::*;

    #[test]
    fn the_session_context_names_the_operator_and_the_outbox() {
        let base = temp_dir("context-outbox");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        write(&config.content_dir().join("CLAUDE.md"), "# Briefing\n");
        write(&config.operator_file(), "gabriele\n");
        write(&config.outbox_dir().join("2026-09-30-a.md"), "note");
        write(&config.rejected_dir().join("2026-09-29-b.md"), "note");

        let json: Value = serde_json::from_str(&session_context(&config).unwrap()).unwrap();
        let text = json["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();

        assert!(text.contains("# Briefing"), "{text}");
        assert!(text.contains("The operator is `gabriele`"), "{text}");
        assert!(
            text.contains(&config.outbox_dir().display().to_string()),
            "{text}"
        );
        assert!(
            text.contains("1 note(s) wait there now, and 1 were rejected"),
            "{text}"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_session_context_says_when_no_operator_is_named() {
        let base = temp_dir("context-no-operator");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        write(&config.content_dir().join("CLAUDE.md"), "# Briefing\n");
        // A file that someone edited into another shape names nobody.
        write(&config.operator_file(), "Gabriele Rossi\n");

        let context = session_context(&config).unwrap();

        assert!(context.contains("named no operator"), "{context}");
        assert!(!context.contains("Gabriele Rossi"), "{context}");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_session_with_no_content_gets_no_context_at_all() {
        let base = temp_dir("context-empty");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        write(&config.operator_file(), "gabriele\n");
        assert_eq!(session_context(&config).unwrap(), "{}");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn keeps_a_file_that_fits_under_its_cap() {
        assert_eq!(cut("short", 1024, "x.md"), "short");
    }

    #[test]
    fn cuts_a_file_past_its_cap_and_says_so() {
        let body = "x".repeat(3000);
        let out = cut(&body, 1024, "agent-memory/OPEN-THREADS.md");
        assert!(out.starts_with(&"x".repeat(1024)));
        assert!(out.contains("cut at 1 KiB of 3 KiB"));
        assert!(out.contains("agent-memory/OPEN-THREADS.md"));
    }

    #[test]
    fn cuts_a_multi_byte_file_without_panicking() {
        // 1024 lands inside a two-byte character, so a naive truncate panics.
        let body = "é".repeat(2000);
        let out = cut(&body, 1025, "x.md");
        assert!(out.contains("cut at 1 KiB"));
    }

    #[test]
    fn every_per_file_cap_fits_inside_the_overall_cap() {
        let total: usize = CONTEXT_FILES.iter().map(|(_, _, cap)| cap).sum();
        assert!(
            total <= MAX_CONTEXT_BYTES,
            "the per-file caps total {total}, past the overall {MAX_CONTEXT_BYTES}"
        );
    }

    #[test]
    fn cuts_only_on_a_character_boundary() {
        let text = "é".repeat(100);
        // 5 is inside the third character, whose bytes are 4 and 5.
        assert_eq!(floor_char_boundary(&text, 5), 4);
        assert_eq!(floor_char_boundary(&text, 4), 4);
        assert_eq!(floor_char_boundary("abc", 99), 3);
    }
}
