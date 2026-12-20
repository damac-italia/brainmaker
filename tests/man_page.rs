// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests ensuring `docs/man/brainmaker.md` covers every command,
//! option, and environment variable printed by `brainmaker --help` and
//! `brainmaker admin --help`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn run_help(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_brainmaker"))
        .args(args)
        .output()
        .expect("brainmaker binary must run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "help command {args:?} exited with {:?}",
        output.status.code()
    );
    String::from_utf8(output.stdout).expect("help output must be UTF-8")
}

fn read_man_page() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("man")
        .join("brainmaker.md");
    fs::read_to_string(&path).expect("docs/man/brainmaker.md must exist")
}

/// Returns the lines belonging to a top-level `HEADER:` section in help output.
fn section_lines<'a>(help: &'a str, header: &str) -> Vec<&'a str> {
    let mut in_section = false;
    let mut lines = Vec::new();
    for line in help.lines() {
        if !line.starts_with(' ') && line.ends_with(':') {
            if in_section {
                break;
            }
            if line == header {
                in_section = true;
            }
            continue;
        }
        if in_section {
            lines.push(line);
        }
    }
    lines
}

/// Extracts command names introduced at 4-space indentation in `COMMANDS:`.
fn extract_commands(help: &str) -> BTreeSet<String> {
    let mut commands = BTreeSet::new();
    for line in section_lines(help, "COMMANDS:") {
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        if rest.is_empty() || rest.starts_with(' ') {
            continue;
        }
        if let Some(word) = rest.split_whitespace().next()
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        {
            commands.insert(word.to_string());
        }
    }
    commands
}

/// Extracts every `-x` and `--name` option mentioned in `OPTIONS:`.
fn extract_options(help: &str) -> BTreeSet<String> {
    let mut options = BTreeSet::new();
    for line in section_lines(help, "OPTIONS:") {
        for raw in line.split_whitespace() {
            let trimmed = raw.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'));
            if let Some(name) = trimmed.strip_prefix("--") {
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                    options.insert(trimmed.to_string());
                }
            } else if let Some(short) = trimmed.strip_prefix('-')
                && short.len() == 1
                && short.chars().all(|c| c.is_ascii_alphabetic())
            {
                options.insert(trimmed.to_string());
            }
        }
    }
    options
}

/// Extracts environment variable names introduced at 4-space indentation in `ENVIRONMENT:`.
fn extract_env_vars(help: &str) -> BTreeSet<String> {
    let mut vars = BTreeSet::new();
    for line in section_lines(help, "ENVIRONMENT:") {
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        if rest.is_empty() || rest.starts_with(' ') {
            continue;
        }
        if let Some(word) = rest.split_whitespace().next()
            && word.contains('_')
            && word
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            vars.insert(word.to_string());
        }
    }
    vars
}

fn is_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// Checks whether `needle` appears in `haystack` bounded by non-token characters.
fn contains_token(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let needle_len = needle.len();
    let mut start = 0;
    while let Some(offset) = haystack[start..].find(needle) {
        let index = start + offset;
        let before_ok = index == 0 || !is_token_char(bytes[index - 1]);
        let after_index = index + needle_len;
        let after_ok = after_index == bytes.len() || !is_token_char(bytes[after_index]);
        if before_ok && after_ok {
            return true;
        }
        start = index + 1;
    }
    false
}

#[test]
fn main_help_commands_options_and_environment_are_in_brainmaker_man_page() {
    let help = run_help(&["--help"]);
    let man = read_man_page();

    let commands = extract_commands(&help);
    let options = extract_options(&help);
    let env_vars = extract_env_vars(&help);

    assert!(
        !commands.is_empty(),
        "must extract commands from brainmaker --help"
    );
    assert!(
        !options.is_empty(),
        "must extract options from brainmaker --help"
    );
    assert!(
        !env_vars.is_empty(),
        "must extract environment variables from brainmaker --help"
    );

    let missing_commands: Vec<&String> = commands
        .iter()
        .filter(|command| !contains_token(&man, command))
        .collect();
    let missing_options: Vec<&String> = options
        .iter()
        .filter(|option| !contains_token(&man, option))
        .collect();
    let missing_env_vars: Vec<&String> = env_vars
        .iter()
        .filter(|var| !contains_token(&man, var))
        .collect();

    assert!(
        missing_commands.is_empty(),
        "commands from brainmaker --help missing from docs/man/brainmaker.md: {missing_commands:?}"
    );
    assert!(
        missing_options.is_empty(),
        "options from brainmaker --help missing from docs/man/brainmaker.md: {missing_options:?}"
    );
    assert!(
        missing_env_vars.is_empty(),
        "environment variables from brainmaker --help missing from docs/man/brainmaker.md: \
         {missing_env_vars:?}"
    );
}

#[test]
fn admin_help_commands_and_options_are_in_brainmaker_man_page() {
    let help = run_help(&["admin", "--help"]);
    let man = read_man_page();

    let commands = extract_commands(&help);
    let options = extract_options(&help);

    assert!(
        !commands.is_empty(),
        "must extract commands from brainmaker admin --help"
    );
    assert!(
        !options.is_empty(),
        "must extract options from brainmaker admin --help"
    );

    let missing_commands: Vec<String> = commands
        .iter()
        .map(|command| format!("admin {command}"))
        .filter(|full_command| !contains_token(&man, full_command))
        .collect();
    let missing_options: Vec<&String> = options
        .iter()
        .filter(|option| !contains_token(&man, option))
        .collect();

    assert!(
        missing_commands.is_empty(),
        "admin commands from brainmaker admin --help missing from docs/man/brainmaker.md: \
         {missing_commands:?}"
    );
    assert!(
        missing_options.is_empty(),
        "options from brainmaker admin --help missing from docs/man/brainmaker.md: \
         {missing_options:?}"
    );
}

#[test]
fn token_match_respects_option_and_word_boundaries() {
    assert!(contains_token("`-y`, `--yes`", "-y"));
    assert!(!contains_token("`--yes` and `--dry-run`", "-y"));
    assert!(contains_token(
        "`BRAINMAKER_API_BASE`",
        "BRAINMAKER_API_BASE"
    ));
    assert!(!contains_token(
        "`BRAINMAKER_API_BASE_EXTRA`",
        "BRAINMAKER_API_BASE"
    ));
}
