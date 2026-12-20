// SPDX-License-Identifier: GPL-3.0-or-later

//! The copy of this binary under the root, and the shell command that names it.
//! The hook and the scheduled agent run that copy.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::config::Config;

/// Puts the running binary where the hook can still find it, and returns that
/// path.
///
/// The hook cannot name the binary by its bare name: nothing puts `brainmaker`
/// on `PATH`, and a shell then answers `brainmaker: command not found` at every
/// session start. Naming the running executable's own path is not enough
/// either, because that path is wherever the archive was unzipped — a Downloads
/// folder that the install instructions tell the reader to delete.
///
/// So the binary is copied under the brainmaker root, which is the one
/// directory that outlives the archive, and the hook names that copy. When the
/// running binary already is that copy, nothing is written, so `self-update`
/// keeps working on the file the hook runs.
pub(super) fn install_program(config: &Config) -> Result<PathBuf> {
    let target = installed_program(config.root());
    let current = std::env::current_exe().context("cannot find this program's own path")?;
    copy_program(&current, &target)?;
    Ok(target)
}

/// The path the hook runs: `<root>/bin/brainmaker`.
pub fn installed_program(root: &Path) -> PathBuf {
    root.join("bin").join(program_name())
}

/// Copies the binary at `from` to `to`, unless both name one file.
///
/// The identity check goes through [`same_file`], not through the two path
/// strings. `link` may run through a symbolic link to the installed copy, or
/// by a path that spells the root differently, and a string comparison then
/// removed the very file it was about to copy: the copy failed with "No such
/// file or directory", and the installed binary was gone.
///
/// The copy lands beside `to` and is renamed over it. A rename never writes
/// into a file that is being executed, which fails with ETXTBSY on some
/// systems, and a running old copy keeps its own inode.
pub fn copy_program(from: &Path, to: &Path) -> Result<()> {
    if same_file(from, to) {
        return Ok(());
    }

    let parent = to
        .parent()
        .with_context(|| format!("{} has no parent directory", to.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;

    let staged = parent.join(format!(".{}-{}.new", program_name(), std::process::id()));
    let result = (|| -> Result<()> {
        fs::copy(from, &staged)
            .with_context(|| format!("cannot copy {} to {}", from.display(), staged.display()))?;
        #[cfg(unix)]
        set_executable(&staged)?;
        fs::rename(&staged, to)
            .with_context(|| format!("cannot move {} to {}", staged.display(), to.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

/// True when both paths name one existing file, whatever links or spellings
/// lie on the way to it.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The file name the copied binary takes.
fn program_name() -> &'static str {
    if cfg!(windows) {
        "brainmaker.exe"
    } else {
        "brainmaker"
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut mode = fs::metadata(path)
        .with_context(|| format!("cannot read {}", path.display()))?
        .permissions();
    mode.set_mode(0o755);
    fs::set_permissions(path, mode)
        .with_context(|| format!("cannot set the mode on {}", path.display()))
}

/// Writes `text` as one double-quoted shell word.
///
/// Inside double quotes a shell gives a meaning to four characters: `$`, the
/// backtick, `"`, and `\`. Each one gets a backslash in front. Every other
/// character is written as it stands, a non-ASCII one included, because the
/// shell reads the bytes and not an escape.
///
/// A control character is refused. No quoting carries a line break through
/// both a shell and a property list, and a path that holds one is a mistake.
fn shell_quote(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if c.is_control() {
            bail!("the path {text:?} holds a control character, which a hook command cannot carry");
        }
        if matches!(c, '$' | '`' | '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    Ok(out)
}

/// The start of every command that names the installed binary: the full path,
/// quoted, and the root it must use.
///
/// The path is quoted because nothing puts this binary on `PATH`, so the
/// command must carry the whole path, and a home directory may hold a space.
/// The root is named because without it the command takes the default root,
/// which is the wrong one whenever `link` ran with `--dir`.
///
/// The quoting follows the shell's rules; see `shell_quote`.
pub fn command_prefix(program: &Path, root: Option<&Path>) -> Result<String> {
    let exe = shell_quote(&program.display().to_string())?;
    match root {
        Some(path) => Ok(format!(
            "{exe} --dir {}",
            shell_quote(&path.display().to_string())?
        )),
        None => Ok(exe),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{temp_dir, write};
    use super::*;

    #[cfg(unix)]
    #[test]
    fn copying_through_a_link_to_the_target_leaves_the_target_alone() {
        // `link` run through a symbolic link to the installed copy used to
        // remove that copy and then fail to copy it onto itself.
        let base = temp_dir("copy-self");
        let target = base.join("bin").join("brainmaker");
        write(&target, "installed\n");
        let alias = base.join("alias");
        std::os::unix::fs::symlink(&target, &alias).unwrap();

        copy_program(&alias, &target).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "installed\n");
        assert!(same_file(&alias, &target));
        assert!(!same_file(&base.join("absent"), &target));
        fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn copies_a_binary_from_elsewhere_and_makes_it_executable() {
        use std::os::unix::fs::PermissionsExt;

        let base = temp_dir("copy-new");
        let source = base.join("Downloads").join("brainmaker");
        write(&source, "new\n");
        let target = base.join("root").join("bin").join("brainmaker");
        write(&target, "old\n");

        copy_program(&source, &target).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "got {mode:o}");
        // No staging file is left beside the target.
        let leftovers: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["brainmaker".to_string()]);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_command_prefix_quotes_the_path_and_names_the_root() {
        assert_eq!(
            command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap(),
            "\"/opt/bm/bin/brainmaker\""
        );
        assert_eq!(
            command_prefix(
                Path::new("/My Apps/brainmaker"),
                Some(Path::new("/My Root"))
            )
            .unwrap(),
            "\"/My Apps/brainmaker\" --dir \"/My Root\""
        );
    }

    #[test]
    fn escapes_the_characters_that_a_shell_expands() {
        assert_eq!(shell_quote("/a$b").unwrap(), "\"/a\\$b\"");
        assert_eq!(shell_quote("/a`b").unwrap(), "\"/a\\`b\"");
        assert_eq!(shell_quote("/a\"b").unwrap(), "\"/a\\\"b\"");
        assert_eq!(shell_quote("/a\\b").unwrap(), "\"/a\\\\b\"");
    }

    #[test]
    fn writes_a_non_ascii_path_as_it_stands() {
        // macOS stores a file name in decomposed form: `e`, then a combining
        // accent. The `{:?}` formatter wrote that accent as the text `\u{301}`,
        // which a shell does not read.
        let quoted = shell_quote("/Users/rene\u{301}/root").unwrap();
        assert!(quoted.contains('\u{301}'), "{quoted}");
        assert!(!quoted.contains("\\u{"), "{quoted}");
        assert_eq!(quoted, "\"/Users/rene\u{301}/root\"");
    }

    #[test]
    fn keeps_a_single_quote_and_a_space() {
        assert_eq!(shell_quote("/My App's/x").unwrap(), "\"/My App's/x\"");
    }

    #[test]
    fn refuses_a_path_that_holds_a_line_break() {
        assert!(shell_quote("/a\nb").is_err());
        assert!(command_prefix(Path::new("/a\nb"), None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_reads_the_quoted_path_back() {
        // The shell that runs the hook is the judge of the quoting, so run one.
        // The backtick path would run `echo x` if the quoting let it through.
        for path in [
            "/a b",
            "/a$HOME",
            "/a`echo x`b",
            "/a\"b",
            "/a\\b",
            "/rene\u{301}",
        ] {
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("printf %s {}", shell_quote(path).unwrap()))
                .output()
                .unwrap();
            assert_eq!(
                output.stdout,
                path.as_bytes(),
                "the shell read {path:?} back as {:?}, stderr {:?}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
