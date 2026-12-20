// SPDX-License-Identifier: GPL-3.0-or-later

//! The `SessionStart` hook in the user's `settings.json`. This module adds the
//! hook, finds its entries, and removes it again.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::files::{read_if_present, write_atomic};
use super::{LinkError, MARKER};
use crate::files::FileContext;

/// Adds or removes the `SessionStart` hook. Returns true when the file changed.
///
/// `prefix` is the [`super::command_prefix`] to install, or `None` to remove the hook.
pub(super) fn write_settings(claude: &Path, prefix: Option<&str>) -> Result<bool, LinkError> {
    let path = claude.join("settings.json");
    let mut root: Map<String, Value> = match read_if_present(&path)? {
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(&text).map_err(|source| LinkError::NotAnObject {
                path: path.clone(),
                source,
            })?
        }
        _ => Map::new(),
    };
    let before = root.clone();

    // Drop any hook entry this module wrote before, so a second run neither
    // duplicates the hook nor keeps a command from an older version. Single
    // entries go, so a command the user added to the same group stays. A group
    // goes only when this run removed its last entry: a group that was already
    // empty belongs to the user.
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err(LinkError::HooksNotAnObject { path });
    };
    if let Some(Value::Array(groups)) = hooks.get_mut("SessionStart") {
        groups.retain_mut(|group| {
            let Some(Value::Array(entries)) = group.get_mut("hooks") else {
                return true;
            };
            let held = entries.len();
            entries.retain(|entry| !is_ours(entry));
            let removed_any = entries.len() < held;
            !(removed_any && entries.is_empty())
        });
        if groups.is_empty() {
            hooks.remove("SessionStart");
        }
    }

    if let Some(prefix) = prefix {
        let group = json!({
            "hooks": [
                {
                    "type": "command",
                    "command": format!("{prefix} sync --quiet --no-update-check # {MARKER}"),
                    "timeout": 60
                },
                {
                    "type": "command",
                    "command": format!("{prefix} session-context # {MARKER}"),
                    "timeout": 15
                }
            ]
        });
        match hooks.entry("SessionStart") {
            serde_json::map::Entry::Occupied(mut slot) => {
                if let Some(list) = slot.get_mut().as_array_mut() {
                    list.push(group);
                } else {
                    return Err(LinkError::NotAList { path });
                }
            }
            serde_json::map::Entry::Vacant(slot) => {
                slot.insert(json!([group]));
            }
        }
    }

    if root
        .get("hooks")
        .is_some_and(|value| value.as_object().is_some_and(serde_json::Map::is_empty))
    {
        root.remove("hooks");
    }

    if root == before {
        return Ok(false);
    }

    fs::create_dir_all(claude).at("create", claude)?;
    let text = serde_json::to_string_pretty(&Value::Object(root)).map_err(LinkError::Json)?;
    write_atomic(&path, &format!("{text}\n"))?;
    Ok(true)
}

/// True when this module wrote the hook entry.
///
/// Every command that `link` writes ends with the marker as a shell comment.
/// A command that only mentions the marker somewhere else is the user's own.
pub(super) fn is_ours(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|command| command.trim_end().ends_with(&format!("# {MARKER}")))
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{temp_dir, write};
    use super::super::program::command_prefix;
    use super::*;

    #[test]
    fn adds_the_hook_once_and_removes_it_again() {
        let base = temp_dir("settings");
        let claude = base.join("claude");
        fs::create_dir_all(&claude).unwrap();
        write(
            &claude.join("settings.json"),
            r#"{"model": "opus", "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "echo mine"}]}]}}"#,
        );

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );
        assert!(
            !write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap(),
            "second run is a no-op"
        );

        let text = fs::read_to_string(claude.join("settings.json")).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        let groups = value["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(groups.len(), 2, "the user's own group survives");
        assert_eq!(value["model"], "opus", "unrelated settings survive");
        assert_eq!(text.matches(MARKER).count(), 2);

        assert!(write_settings(&claude, None).unwrap());
        let value: Value =
            serde_json::from_str(&fs::read_to_string(claude.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(value["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(value["model"], "opus");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn unlink_keeps_a_command_the_user_added_to_our_group() {
        // `unlink` used to drop the whole group, so a command the user had put
        // beside ours went with it.
        let base = temp_dir("settings-shared-group");
        let claude = base.join("claude");
        let path = claude.join("settings.json");
        let prefix = command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap();
        assert!(write_settings(&claude, Some(&prefix)).unwrap());

        let mut value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        value
            .pointer_mut("/hooks/SessionStart/0/hooks")
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(json!({"type": "command", "command": "echo mine"}));
        write(&path, &serde_json::to_string_pretty(&value).unwrap());

        assert!(write_settings(&claude, None).unwrap());

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("echo mine"), "{text}");
        assert!(!text.contains(MARKER), "{text}");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn keeps_a_command_that_only_mentions_the_marker() {
        // A command that names the marker anywhere but at the end is the
        // user's own, and `unlink` used to drop its group.
        let base = temp_dir("settings-mention");
        let claude = base.join("claude");
        let path = claude.join("settings.json");
        let original = r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "grep brainmaker-link ~/.claude/settings.json"}]}]}}"#;
        write(&path, original);

        assert!(!write_settings(&claude, None).unwrap());

        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_hook_names_the_binary_by_its_full_path() {
        // A bare name fails: nothing puts this binary on PATH, and a shell
        // answers "brainmaker: command not found" at every session start.
        let base = temp_dir("hook-path");
        let claude = base.join("claude");
        let program = base.join("bin").join("brainmaker");

        write_settings(&claude, Some(&command_prefix(&program, None).unwrap())).unwrap();
        let text = fs::read_to_string(claude.join("settings.json")).unwrap();

        // Every command starts with the full path, quoted for the shell. The
        // text of the file cannot be searched for the path itself: on Windows
        // the shell quoting and then JSON each double a backslash.
        let prefix = command_prefix(&program, None).unwrap();
        assert!(prefix.contains("hook-path"), "{prefix}");
        let settings: serde_json::Value = serde_json::from_str(&text).unwrap();
        let hooks = settings["hooks"]["SessionStart"][0]["hooks"]
            .as_array()
            .unwrap();
        assert!(!hooks.is_empty(), "{text}");
        for hook in hooks {
            let command = hook["command"].as_str().unwrap();
            assert!(command.starts_with(&format!("{prefix} ")), "{command}");
        }
        assert!(
            !text.contains("\"brainmaker sync"),
            "the command must not start with a bare name: {text}"
        );
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_hook_quotes_a_path_that_holds_a_space() {
        let base = temp_dir("hook-space");
        let claude = base.join("claude");
        let program = base.join("My Apps").join("brainmaker");

        write_settings(&claude, Some(&command_prefix(&program, None).unwrap())).unwrap();
        let value: Value =
            serde_json::from_str(&fs::read_to_string(claude.join("settings.json")).unwrap())
                .unwrap();
        let command = value["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(command.starts_with('"'), "unquoted path in {command}");
        assert!(command.contains("My Apps"));
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn writes_the_hook_into_a_file_that_does_not_exist_yet() {
        let base = temp_dir("fresh-settings");
        let claude = base.join("claude");

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );
        let value: Value =
            serde_json::from_str(&fs::read_to_string(claude.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(value["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn keeps_the_key_order_of_the_settings() {
        // Without `preserve_order` every object came back sorted by key, which
        // turned a hand-ordered file into one large diff.
        let base = temp_dir("settings-order");
        let claude = base.join("claude");
        fs::create_dir_all(&claude).unwrap();
        write(
            &claude.join("settings.json"),
            r#"{"zeta": 1, "model": "opus", "alpha": {"b": 1, "a": 2}}"#,
        );

        assert!(
            write_settings(
                &claude,
                Some(&command_prefix(Path::new("/opt/bm/bin/brainmaker"), None).unwrap())
            )
            .unwrap()
        );

        let text = fs::read_to_string(claude.join("settings.json")).unwrap();
        let at = |key: &str| {
            text.find(key)
                .unwrap_or_else(|| panic!("{key} is missing from {text}"))
        };
        assert!(
            at("\"zeta\"") < at("\"model\""),
            "top level reordered: {text}"
        );
        assert!(
            at("\"model\"") < at("\"alpha\""),
            "top level reordered: {text}"
        );
        assert!(at("\"b\"") < at("\"a\""), "nested keys reordered: {text}");
        fs::remove_dir_all(&base).ok();
    }
}
