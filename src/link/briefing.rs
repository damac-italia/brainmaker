// SPDX-License-Identifier: GPL-3.0-or-later

//! The marked block in the user's `CLAUDE.md`. This module writes and removes
//! that block, and refuses a damaged one.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::files::{read_if_present, write_atomic};
use super::{BLOCK_END, BLOCK_START, MARKER};

/// Adds or removes the marked block in `CLAUDE.md`. Returns true on a change.
///
/// `prefix` is the [`command_prefix`] the block tells the reader to run, or
/// `None` to remove the block. The block names the full command, because a
/// bare `brainmaker unlink` fails: nothing puts the binary on `PATH`.
pub(super) fn write_briefing(content: &Path, claude: &Path, prefix: Option<&str>) -> Result<bool> {
    let path = claude.join("CLAUDE.md");
    let existing = read_if_present(&path)?.unwrap_or_default();
    let stripped = strip_block(&existing, &path)?;

    let updated = if let Some(prefix) = prefix {
        let block = format!(
            "{BLOCK_START}\n\
             # Shared content\n\n\
             `brainmaker` keeps `{}` in step with the team's server. It holds the shared \
             briefing, the wiki, and the agent memory. Read `CLAUDE.md` there before any \
             non-trivial action, and follow the `[[wiki/...]]` pointers it gives rather than \
             loading the whole directory.\n\n\
             Run `{prefix} unlink` to remove this block and the linked skills.\n\
             {BLOCK_END}",
            content.display()
        );
        if stripped.trim().is_empty() {
            format!("{block}\n")
        } else {
            format!("{}\n\n{block}\n", stripped.trim_end())
        }
    } else if stripped.trim().is_empty() {
        String::new()
    } else {
        format!("{}\n", stripped.trim_end())
    };

    if updated == existing {
        return Ok(false);
    }

    fs::create_dir_all(claude).with_context(|| format!("cannot create {}", claude.display()))?;
    if updated.is_empty() && path.is_file() {
        // The file held nothing but our block, so leave no empty file behind.
        fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
        return Ok(true);
    }
    write_atomic(&path, &updated)?;
    Ok(true)
}

/// Returns `text` without the marked block, if it holds one.
///
/// The text must hold no marker, or one start marker followed by one end
/// marker. Any other shape is an error and removes nothing: a guess at which
/// markers belong together would delete text that the user wrote.
fn strip_block(text: &str, path: &Path) -> Result<String> {
    let starts = text.matches(BLOCK_START).count();
    let ends = text.matches(BLOCK_END).count();
    match (starts, ends, text.find(BLOCK_START), text.find(BLOCK_END)) {
        (0, 0, _, _) => Ok(text.to_string()),
        (1, 1, Some(start), Some(end)) if start < end => {
            let after = end + BLOCK_END.len();
            Ok(format!("{}{}", &text[..start], &text[after..]))
        }
        _ => bail!(
            "{} holds a damaged brainmaker block: {starts} start marker(s) and {ends} end \
             marker(s). Remove the lines that hold \"{MARKER}\" from the file by hand, then \
             run the command again",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{temp_dir, write};
    use super::super::program::command_prefix;
    use super::*;

    #[test]
    fn the_briefing_block_names_a_command_that_can_run() {
        // A bare `brainmaker unlink` fails: nothing puts the binary on PATH.
        let base = temp_dir("briefing-command");
        let content = base.join("content");
        let claude = base.join("claude");
        let prefix = command_prefix(
            Path::new("/opt/bm/bin/brainmaker"),
            Some(Path::new("/opt/bm")),
        )
        .unwrap();

        write_briefing(&content, &claude, Some(&prefix)).unwrap();
        let text = fs::read_to_string(claude.join("CLAUDE.md")).unwrap();
        assert!(
            text.contains("Run `\"/opt/bm/bin/brainmaker\" --dir \"/opt/bm\" unlink`"),
            "{text}"
        );
        assert!(!text.contains("Run `brainmaker unlink`"), "{text}");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn keeps_the_text_the_user_wrote_around_the_block() {
        let base = temp_dir("briefing");
        let content = base.join("content");
        let claude = base.join("claude");
        fs::create_dir_all(&claude).unwrap();
        write(&claude.join("CLAUDE.md"), "# Mine\n\nKeep this.\n");

        assert!(write_briefing(&content, &claude, Some("\"/opt/bm/bin/brainmaker\"")).unwrap());
        let text = fs::read_to_string(claude.join("CLAUDE.md")).unwrap();
        assert!(text.starts_with("# Mine\n\nKeep this."));
        assert!(text.contains(BLOCK_START) && text.contains(BLOCK_END));

        assert!(
            !write_briefing(&content, &claude, Some("\"/opt/bm/bin/brainmaker\"")).unwrap(),
            "idempotent"
        );

        assert!(write_briefing(&content, &claude, None).unwrap());
        assert_eq!(
            fs::read_to_string(claude.join("CLAUDE.md")).unwrap(),
            "# Mine\n\nKeep this.\n"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn removes_a_briefing_file_that_held_only_our_block() {
        let base = temp_dir("briefing-only");
        let content = base.join("content");
        let claude = base.join("claude");

        assert!(write_briefing(&content, &claude, Some("\"/opt/bm/bin/brainmaker\"")).unwrap());
        assert!(claude.join("CLAUDE.md").is_file());
        assert!(write_briefing(&content, &claude, None).unwrap());
        assert!(!claude.join("CLAUDE.md").exists());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn refuses_a_briefing_that_is_not_text() {
        // One invalid byte used to read as an empty file, and `link` then wrote
        // its block over everything the user had kept in `CLAUDE.md`.
        let base = temp_dir("briefing-not-text");
        let content = base.join("content");
        let claude = base.join("claude");
        fs::create_dir_all(&claude).unwrap();
        let bytes: &[u8] = b"# Mine\n\xff\xfe\n";
        fs::write(claude.join("CLAUDE.md"), bytes).unwrap();

        let result = write_briefing(&content, &claude, Some("\"/opt/bm/bin/brainmaker\""));

        assert!(
            result.is_err(),
            "a briefing that cannot be read is an error"
        );
        assert_eq!(fs::read(claude.join("CLAUDE.md")).unwrap(), bytes);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn strips_a_block_and_leaves_text_that_holds_none() {
        let path = Path::new("CLAUDE.md");
        assert_eq!(strip_block("plain", path).unwrap(), "plain");
        let text = format!("a\n{BLOCK_START}\nx\n{BLOCK_END}\nb");
        assert_eq!(strip_block(&text, path).unwrap(), "a\n\nb");
    }

    #[test]
    fn refuses_a_start_marker_with_no_end() {
        let text = format!("mine\n{BLOCK_START}\nx\n");

        let error = strip_block(&text, Path::new("CLAUDE.md")).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("1 start marker(s) and 0 end marker(s)"),
            "{error}"
        );
    }

    #[test]
    fn refuses_an_end_marker_before_the_start() {
        let text = format!("{BLOCK_END}\nmine\n{BLOCK_START}\n");

        let error = strip_block(&text, Path::new("CLAUDE.md")).unwrap_err();

        assert!(
            error.to_string().contains("damaged brainmaker block"),
            "{error}"
        );
    }

    #[test]
    fn refuses_two_blocks() {
        let text = format!("{BLOCK_START}\na\n{BLOCK_END}\nmine\n{BLOCK_START}\nb\n{BLOCK_END}\n");

        let error = strip_block(&text, Path::new("CLAUDE.md")).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("2 start marker(s) and 2 end marker(s)"),
            "{error}"
        );
    }

    #[test]
    fn a_damaged_block_leaves_the_briefing_as_it_is() {
        // With the end line deleted by hand, the next run appended a second
        // block, and the run after that paired the first start marker with the
        // new end marker and deleted the text between them.
        let base = temp_dir("briefing-damaged");
        let content = base.join("content");
        let claude = base.join("claude");
        let original = format!("# Mine\n\nKeep this.\n\n{BLOCK_START}\nleft over\n\nAlso mine.\n");
        write(&claude.join("CLAUDE.md"), &original);

        let result = write_briefing(&content, &claude, Some("\"/opt/bm/bin/brainmaker\""));

        assert!(result.is_err(), "a damaged block is an error");
        assert_eq!(
            fs::read_to_string(claude.join("CLAUDE.md")).unwrap(),
            original
        );
        fs::remove_dir_all(&base).ok();
    }
}
