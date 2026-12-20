// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads and atomic writes of the files this module manages. A write keeps the
//! mode of the file and follows a symbolic link at its path.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Reads the text of `path`, or `None` when no file is there.
///
/// Any other failure is an error. A file that exists but cannot be read must
/// never count as empty: the caller would then write over text it never saw.
pub(super) fn read_if_present(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| {
            format!(
                "cannot read {} as text, so it stays as it is",
                path.display()
            )
        }),
    }
}

/// Follows the symbolic links at `path` to the first path that is not one.
///
/// The file at the end may be missing. A link to a file that does not exist
/// yet still names where that file goes, and `fs::canonicalize` fails on it.
/// A chain that never ends, such as a loop of links, is an error.
fn link_target(path: &Path) -> Result<PathBuf> {
    const MAX_LINKS: usize = 40;

    let mut current = path.to_path_buf();
    let mut followed = 0;
    while fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_symlink()) {
        followed += 1;
        if followed > MAX_LINKS {
            bail!(
                "{} passes through more than {MAX_LINKS} symbolic links",
                path.display()
            );
        }
        let link = fs::read_link(&current)
            .with_context(|| format!("cannot read the link {}", current.display()))?;
        current = match current.parent() {
            Some(parent) => parent.join(link),
            None => link,
        };
    }
    Ok(current)
}

/// Replaces `path` with `text` through a temporary file and a rename, so that
/// a run that stops part-way leaves the previous file whole.
///
/// When `path` is a symbolic link, the file it names is replaced and the link
/// stays, which is what a plain write did. The mode of an existing file is
/// kept.
pub(super) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    // Replace the file a link names, so that the link itself stays.
    let target = link_target(path)?;
    let parent = target
        .parent()
        .with_context(|| format!("{} has no parent directory", target.display()))?;
    let name = target
        .file_name()
        .with_context(|| format!("{} has no file name", target.display()))?
        .to_string_lossy();
    let staged = parent.join(format!(".{name}.brainmaker-{}.tmp", std::process::id()));

    let result = (|| -> Result<()> {
        fs::write(&staged, text).with_context(|| format!("cannot write {}", staged.display()))?;
        if let Ok(meta) = fs::metadata(&target) {
            fs::set_permissions(&staged, meta.permissions())
                .with_context(|| format!("cannot set the mode on {}", staged.display()))?;
        }
        fs::rename(&staged, &target)
            .with_context(|| format!("cannot move {} to {}", staged.display(), target.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{temp_dir, write};
    use super::super::program::command_prefix;
    use super::super::settings::write_settings;
    use super::*;

    #[test]
    fn leaves_no_temporary_file_beside_the_settings() {
        let base = temp_dir("settings-temp");
        let claude = base.join("claude");

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );

        let names: Vec<String> = fs::read_dir(&claude)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.contains(&"settings.json".to_string()),
            "got {names:?}"
        );
        assert!(
            names.iter().all(|name| !name.contains(".brainmaker-")),
            "a temporary file was left behind: {names:?}"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_link_and_keeps_the_link() {
        // A dotfiles manager keeps the real file elsewhere and links it in.
        // Renaming over the link would swap it for a regular file.
        let base = temp_dir("settings-link");
        let claude = base.join("claude");
        let real = base.join("dotfiles").join("settings.json");
        write(&real, r#"{"model": "opus"}"#);
        fs::create_dir_all(&claude).unwrap();
        let link = claude.join("settings.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link was replaced by a regular file"
        );
        let text = fs::read_to_string(&real).unwrap();
        assert!(
            text.contains("brainmaker-link"),
            "the file behind the link was not written: {text}"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_dangling_link_and_keeps_the_link() {
        // The file behind the link is not there yet, and a plain write would
        // have created it. The target is relative, as a dotfiles script makes it.
        let base = temp_dir("settings-dangling");
        let claude = base.join("claude");
        let dotfiles = base.join("dotfiles");
        fs::create_dir_all(&claude).unwrap();
        fs::create_dir_all(&dotfiles).unwrap();
        let link = claude.join("settings.json");
        std::os::unix::fs::symlink("../dotfiles/settings.json", &link).unwrap();

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link was replaced by a regular file"
        );
        let real = dotfiles.join("settings.json");
        assert!(real.is_file(), "the file behind the link was not created");
        let text = fs::read_to_string(&real).unwrap();
        assert!(
            text.contains("brainmaker-link"),
            "the file behind the link was not written: {text}"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_mode_of_the_settings() {
        use std::os::unix::fs::PermissionsExt;

        let base = temp_dir("settings-mode");
        let claude = base.join("claude");
        let path = claude.join("settings.json");
        write(&path, r#"{"model": "opus"}"#);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "got {mode:o}");
        fs::remove_dir_all(&base).ok();
    }
}
