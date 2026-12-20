// SPDX-License-Identifier: GPL-3.0-or-later

//! The symbolic links from the user's Claude configuration to the shipped
//! skills. It links them, removes them, and removes a link without touching its
//! target.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::Report;

/// Links every shipped skill into `~/.claude/skills`.
pub(super) fn link_skills(content: &Path, claude: &Path, report: &mut Report) -> Result<()> {
    let source_root = content.join(".claude").join("skills");
    if !source_root.is_dir() {
        return Ok(());
    }
    let target_root = claude.join("skills");
    fs::create_dir_all(&target_root)
        .with_context(|| format!("cannot create {}", target_root.display()))?;

    for (name, source) in shipped_skills(&source_root)? {
        let target = target_root.join(&name);
        match fs::symlink_metadata(&target) {
            Err(_) => {
                make_symlink(&source, &target)?;
                report.linked.push(name);
            }
            Ok(meta) if meta.is_symlink() => {
                let current = fs::read_link(&target).unwrap_or_default();
                if current == source {
                    report.unchanged.push(name);
                } else if current.starts_with(content) {
                    // Ours, but pointing at an older layout. Replace it.
                    remove_link(&target)
                        .with_context(|| format!("cannot remove {}", target.display()))?;
                    make_symlink(&source, &target)?;
                    report.linked.push(name);
                } else {
                    report.skipped.push((
                        name,
                        format!("a link to {} is already there", current.display()),
                    ));
                }
            }
            Ok(_) => report.skipped.push((
                name,
                "a directory of that name is already there".to_string(),
            )),
        }
    }
    Ok(())
}

/// Removes the links this module made.
pub(super) fn unlink_skills(content: &Path, claude: &Path, report: &mut Report) -> Result<()> {
    let target_root = claude.join("skills");
    if !target_root.is_dir() {
        return Ok(());
    }

    let entries = fs::read_dir(&target_root)
        .with_context(|| format!("cannot read {}", target_root.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_symlink() {
            continue;
        }
        // Only a link into the content directory is ours.
        if fs::read_link(&path).is_ok_and(|target| target.starts_with(content)) {
            remove_link(&path).with_context(|| format!("cannot remove {}", path.display()))?;
            report
                .removed
                .push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(())
}

/// Removes the symbolic link `path`, and not what it names.
pub(crate) fn remove_link(path: &Path) -> std::io::Result<()> {
    let removed = fs::remove_file(path);
    // Windows keeps a link to a directory as a directory entry, which only
    // remove_dir takes away. It removes the link, never the target.
    #[cfg(windows)]
    {
        if removed.is_err() {
            return fs::remove_dir(path);
        }
    }
    removed
}

/// Every directory under `root` that holds a `SKILL.md`, by name.
fn shipped_skills(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    let entries = fs::read_dir(root).with_context(|| format!("cannot read {}", root.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() && path.join("SKILL.md").is_file() {
            found.insert(entry.file_name().to_string_lossy().into_owned(), path);
        }
    }
    Ok(found)
}

#[cfg(unix)]
fn make_symlink(source: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(source, target)
        .with_context(|| format!("cannot link {} to {}", target.display(), source.display()))
}

#[cfg(windows)]
fn make_symlink(source: &Path, target: &Path) -> Result<()> {
    std::os::windows::fs::symlink_dir(source, target).with_context(|| {
        format!(
            "cannot link {} to {}. Windows grants this to an administrator, or to any user \
             with Developer Mode enabled",
            target.display(),
            source.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{content_with_skills, temp_dir, write};
    use super::*;

    #[test]
    fn finds_only_a_directory_that_holds_a_skill_file() {
        let base = temp_dir("shipped");
        content_with_skills(&base, &["query", "ingest"]);
        // A directory with no SKILL.md is not a skill.
        fs::create_dir_all(base.join(".claude").join("skills").join("notes")).unwrap();

        let found = shipped_skills(&base.join(".claude").join("skills")).unwrap();
        assert_eq!(
            found.keys().cloned().collect::<Vec<_>>(),
            vec!["ingest".to_string(), "query".to_string()]
        );
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn links_every_skill_and_says_so_only_once() {
        let base = temp_dir("links");
        let content = base.join("content");
        let claude = base.join("claude");
        content_with_skills(&content, &["query", "today"]);

        let mut first = Report::default();
        link_skills(&content, &claude, &mut first).unwrap();
        assert_eq!(first.linked, vec!["query".to_string(), "today".to_string()]);
        assert!(
            claude
                .join("skills")
                .join("query")
                .join("SKILL.md")
                .is_file()
        );

        // A second run changes nothing.
        let mut second = Report::default();
        link_skills(&content, &claude, &mut second).unwrap();
        assert!(second.linked.is_empty());
        assert_eq!(second.unchanged.len(), 2);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn refuses_to_replace_a_skill_the_user_owns() {
        let base = temp_dir("owned");
        let content = base.join("content");
        let claude = base.join("claude");
        content_with_skills(&content, &["query"]);
        write(
            &claude.join("skills").join("query").join("SKILL.md"),
            "mine\n",
        );

        let mut report = Report::default();
        link_skills(&content, &claude, &mut report).unwrap();
        assert!(report.linked.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(
            fs::read_to_string(claude.join("skills").join("query").join("SKILL.md")).unwrap(),
            "mine\n"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn unlink_removes_our_links_and_leaves_the_rest() {
        let base = temp_dir("unlink");
        let content = base.join("content");
        let claude = base.join("claude");
        content_with_skills(&content, &["query"]);
        write(
            &claude.join("skills").join("mine").join("SKILL.md"),
            "mine\n",
        );

        let mut linked = Report::default();
        link_skills(&content, &claude, &mut linked).unwrap();
        let mut removed = Report::default();
        unlink_skills(&content, &claude, &mut removed).unwrap();

        assert_eq!(removed.removed, vec!["query".to_string()]);
        assert!(
            claude
                .join("skills")
                .join("mine")
                .join("SKILL.md")
                .is_file()
        );
        assert!(!claude.join("skills").join("query").exists());
        fs::remove_dir_all(&base).ok();
    }
}
