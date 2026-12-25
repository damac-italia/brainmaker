// SPDX-License-Identifier: GPL-3.0-or-later

//! The note rules: the note name, the frontmatter, and the checks that a
//! note body must pass before push sends it.

use serde::{Deserialize, Serialize};

use super::operator::MAX_NAME_LEN;
use super::{KINDS, is_slug};

/// Longest part of a note name after its date, before `.md`.
pub const MAX_SLUG_LEN: usize = 100;

/// The UTF-8 byte-order mark, which a note may not start with.
const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// The rule that a refused note broke, as one word from a fixed list.
///
/// The reason text beside a rejected note can quote the note. The diagnostic
/// report therefore carries this word, and never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// The entry is a symbolic link.
    Symlink,
    /// The entry is not a regular file.
    NotAFile,
    /// The file could not be read, or it changed while push read it.
    Unreadable,
    /// The name is not `YYYY-MM-DD-<slug>.md`.
    Name,
    /// The note is larger than the limit.
    Size,
    /// The body is empty, is not UTF-8, or holds a NUL or a byte-order mark.
    Text,
    /// The frontmatter does not have the shape that the rules give it.
    Frontmatter,
    /// `kind` is absent, or is not one of the four values.
    Kind,
    /// `domain` is absent, or is not a slug.
    Domain,
    /// The server refused the note with HTTP 400 or 413.
    Server,
}

/// A rule that a note body breaks, and the reason as a person reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Broken {
    pub(super) rule: Rule,
    pub(super) reason: String,
}

impl Broken {
    fn new(rule: Rule, reason: impl Into<String>) -> Self {
        Self {
            rule,
            reason: reason.into(),
        }
    }
}

/// A note name is `YYYY-MM-DD-<slug>.md`, where the slug is lowercase ASCII
/// letters, digits, and `-`, starting with a letter or a digit. The server
/// applies the same rule, and the name becomes a path on the admin's machine.
pub fn validate_name(name: &str) -> Result<(), String> {
    let bad = || {
        format!(
            "the note name {name:?} is not YYYY-MM-DD-<slug>.md, where the slug is 1 to \
             {MAX_SLUG_LEN} lowercase letters, digits, and '-', starting with a letter or a digit"
        )
    };
    let stem = name.strip_suffix(".md").ok_or_else(bad)?;
    let bytes = stem.as_bytes();
    if bytes.len() < 12 {
        return Err(bad());
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    let date_ok = digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b'-';
    let slug = &bytes[11..];
    let slug_ok = slug.len() <= MAX_SLUG_LEN
        && (slug[0].is_ascii_lowercase() || slug[0].is_ascii_digit())
        && slug
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if date_ok && slug_ok {
        Ok(())
    } else {
        Err(bad())
    }
}

/// What the frontmatter of a note says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub kind: String,
    pub domain: String,
}

/// Checks a note body, and reads its frontmatter. The size cap is the
/// caller's. The error names the rule that the body breaks, as a word and as
/// the reason that a person reads.
pub(super) fn check_note(body: &[u8]) -> Result<Note, Broken> {
    if body.is_empty() {
        return Err(Broken::new(Rule::Text, "the note is empty"));
    }
    if body.starts_with(BOM) {
        return Err(Broken::new(
            Rule::Text,
            "the note starts with a byte-order mark",
        ));
    }
    let text = std::str::from_utf8(body)
        .map_err(|_| Broken::new(Rule::Text, "the note is not valid UTF-8"))?;
    if text.contains('\0') {
        return Err(Broken::new(Rule::Text, "the note holds a NUL character"));
    }
    parse_frontmatter(text)
}

/// Reads the frontmatter: `---` and a line end, `key: value` lines, and a line
/// that is exactly `---`.
///
/// Only the keys a note needs are read. Indented lines and list items belong
/// to the key above them, and blank lines and comments carry nothing.
fn parse_frontmatter(text: &str) -> Result<Note, Broken> {
    let shape = |reason: String| Broken::new(Rule::Frontmatter, reason);
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or_else(|| shape("the note does not start with a --- line".to_string()))?;

    let mut seen: Vec<&str> = Vec::new();
    let mut kind = None;
    let mut domain = None;
    let mut closed = false;
    for (index, raw) in rest.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line == "---" {
            closed = true;
            break;
        }
        if hides_a_line(line) {
            return Err(shape(format!(
                "line {} of the frontmatter holds a line break that is not LF or CRLF",
                index + 2
            )));
        }
        match classify(line) {
            Line::Ignored => {}
            Line::Other => {
                // Line 1 is the opening ---, so the first line here is line 2.
                return Err(shape(format!(
                    "line {} of the frontmatter is not `key: value`, an indented line, a list \
                     item, or a comment",
                    index + 2
                )));
            }
            Line::Key(key, value) => {
                if seen.contains(&key) {
                    return Err(shape(format!("the frontmatter repeats the key {key}")));
                }
                seen.push(key);
                match key {
                    "kind" => kind = Some(read_value(key, value).map_err(shape)?),
                    "domain" => domain = Some(read_value(key, value).map_err(shape)?),
                    // Nothing reads the author for attribution, and the
                    // server applies the same value rule to it.
                    "author" => {
                        read_value(key, value).map_err(shape)?;
                    }
                    _ => {}
                }
            }
        }
    }
    if !closed {
        return Err(shape("the frontmatter has no closing --- line".to_string()));
    }

    let kind = kind.ok_or_else(|| Broken::new(Rule::Kind, "the frontmatter has no kind"))?;
    if !KINDS.contains(&kind.as_str()) {
        return Err(Broken::new(
            Rule::Kind,
            format!("the kind {kind:?} is not one of {}", KINDS.join(", ")),
        ));
    }
    let domain =
        domain.ok_or_else(|| Broken::new(Rule::Domain, "the frontmatter has no domain"))?;
    if !is_slug(&domain, MAX_NAME_LEN) {
        return Err(Broken::new(
            Rule::Domain,
            format!(
                "the domain {domain:?} is not 1 to {MAX_NAME_LEN} lowercase letters, digits, \
                 and '-', starting with a letter or a digit"
            ),
        ));
    }
    Ok(Note { kind, domain })
}

/// What one frontmatter line is.
enum Line<'a> {
    /// A `key: value` line at column 0, with the text after the colon.
    Key(&'a str, &'a str),
    /// A blank line, a comment, an indented line, or a list item.
    Ignored,
    /// Anything else.
    Other,
}

fn classify(line: &str) -> Line<'_> {
    if line.trim().is_empty()
        || line.starts_with([' ', '\t', '#'])
        || line == "-"
        || line.starts_with("- ")
        || line.starts_with("-\t")
    {
        return Line::Ignored;
    }
    let Some((key, rest)) = line.split_once(':') else {
        return Line::Other;
    };
    let key_ok = key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    // YAML needs a space after the colon of a mapping key.
    if key_ok && (rest.is_empty() || rest.starts_with([' ', '\t'])) {
        Line::Key(key, rest)
    } else {
        Line::Other
    }
}

/// The value after a key's colon: trimmed, up to its closing quote when it is
/// quoted, and up to ` #` when it is not.
fn read_value(key: &str, rest: &str) -> Result<String, String> {
    let trimmed = rest.trim_start();
    if let Some(quote) = trimmed.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let inner = &trimmed[1..];
        return match inner.find(quote) {
            Some(end) => Ok(inner[..end].to_string()),
            None => Err(format!(
                "the value of {key} opens a quote and does not close it"
            )),
        };
    }
    // `rest` still starts with the space after the colon, so a value that is
    // only a comment reads as empty.
    let bytes = rest.as_bytes();
    let end = (1..bytes.len())
        .find(|&i| bytes[i] == b'#' && matches!(bytes[i - 1], b' ' | b'\t'))
        .unwrap_or(bytes.len());
    Ok(rest[..end].trim().to_string())
}

/// True when `line` holds a character that a YAML reader can take for a line break
/// and that the rules of a note do not: a lone carriage return, a next line, a
/// line separator, or a paragraph separator. A second `review_flags` key could
/// follow it, and the last key wins in many readers.
pub fn hides_a_line(line: &str) -> bool {
    line.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(frontmatter: &str) -> Result<Note, String> {
        check_note(format!("---\n{frontmatter}\n---\n\n# Body\n").as_bytes())
            .map_err(|broken| broken.reason)
    }

    /// The rule that a body breaks.
    fn rule_of(body: &[u8]) -> Rule {
        check_note(body).unwrap_err().rule
    }

    // The vectors of the plan. Synapsis keeps the same ones in its outbox.rs.

    #[test]
    fn the_name_vectors_hold() {
        validate_name("2026-09-29-lezioni-turchi-scatec.md").unwrap();
        for bad in [
            "2026-09-29-Lezioni.md",
            "../x.md",
            ".2026-09-29-a.md",
            "2026-09-29-a.txt",
        ] {
            assert!(validate_name(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn the_frontmatter_vectors_hold() {
        let n = note("kind: fact   # il tipo prevalente\ndomain: damac").unwrap();
        assert_eq!(n.kind, "fact");

        assert!(note("kind: <fact | decision>\ndomain: damac").is_err());

        let n = note("kind: fact\ndomain: \"solarecompleto\"").unwrap();
        assert_eq!(n.domain, "solarecompleto");

        let error = note("kind: fact\nkind: decision\ndomain: damac").unwrap_err();
        assert!(error.contains("repeats the key kind"), "got {error}");

        let error = check_note(b"---\nkind: fact\ndomain: damac\n\n# Body\n")
            .unwrap_err()
            .reason;
        assert!(error.contains("closing"), "got {error}");

        let crlf =
            "---\r\nkind: fact\r\ndomain: damac\r\nauthor: operator-one\r\n---\r\n\r\nBody\r\n";
        let n = check_note(crlf.as_bytes()).unwrap();
        assert_eq!(n.kind, "fact");
        assert_eq!(n.domain, "damac");
    }

    #[test]
    fn a_name_keeps_to_its_pattern() {
        validate_name("2026-09-29-a.md").unwrap();
        validate_name(&format!("2026-09-29-{}.md", "a".repeat(MAX_SLUG_LEN))).unwrap();
        for bad in [
            "",
            ".md",
            "2026-09-29-.md",
            "2026-09-29--a.md",
            "2026-9-29-a.md",
            "2026-09-29-a/b.md",
            "2026-09-29-à.md",
            "2026-09-29-a.MD",
            &format!("2026-09-29-{}.md", "a".repeat(MAX_SLUG_LEN + 1)),
        ] {
            assert!(validate_name(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn kind_and_domain_are_required_and_keys_are_unique() {
        assert!(note("domain: damac").unwrap_err().contains("no kind"));
        assert!(note("kind: fact").unwrap_err().contains("no domain"));
        assert!(note("kind: fact\ndomain: <damac | turchi>").is_err());
        assert!(note("kind: fact\ndomain: damac\nauthor: a\nauthor: b").is_err());
        assert!(note("kind: fact\ndomain: damac\nreview_flags: []\nreview_flags: []").is_err());
        assert!(note("kind: fact\ndomain: damac\nauthor: \"open").is_err());
        let error = note("kind: fact\ndomain: damac\njust words").unwrap_err();
        assert!(error.contains("line 4"), "got {error}");
    }

    #[test]
    fn indented_lines_list_items_and_comments_are_ignored() {
        let n = note("# a comment\nkind: decision\ntags:\n  - one\n- two\nsummary: >\n  kind: fact\n\ndomain: 'turchi'")
            .unwrap();
        assert_eq!(n.kind, "decision");
        assert_eq!(n.domain, "turchi");
    }

    #[test]
    fn the_body_must_be_text_that_starts_with_the_frontmatter() {
        assert!(check_note(b"").is_err());
        assert!(check_note(b"\xEF\xBB\xBF---\nkind: fact\ndomain: d\n---\n").is_err());
        assert!(check_note(b"---\nkind: fact\ndomain: d\n---\n\xff").is_err());
        assert!(check_note(b"---\nkind: fact\ndomain: d\n---\na\0b").is_err());
        assert!(check_note(b"# Title\n---\nkind: fact\ndomain: d\n---\n").is_err());
        check_note(b"---\nkind: fact\ndomain: d\n---").unwrap();
    }

    #[test]
    fn a_line_break_that_only_yaml_sees_breaks_the_frontmatter_rule() {
        for hidden in ['\r', '\u{85}', '\u{2028}', '\u{2029}'] {
            let body = format!("---\nkind: fact\ndomain: d\nx: a{hidden}b\n---\n");
            let broken = check_note(body.as_bytes()).unwrap_err();
            assert_eq!(broken.rule, Rule::Frontmatter, "{hidden:?}");
            assert!(
                broken
                    .reason
                    .contains("line 4 of the frontmatter holds a line break"),
                "{hidden:?}: {}",
                broken.reason
            );
        }
        let crlf = "---\r\nkind: fact\r\ndomain: d\r\n---\r\n";
        assert!(check_note(crlf.as_bytes()).is_ok());
        let body = "---\nkind: fact\ndomain: d\n---\none\u{2028}two\n";
        assert!(check_note(body.as_bytes()).is_ok());
    }

    #[test]
    fn each_broken_rule_has_its_word() {
        assert_eq!(rule_of(b""), Rule::Text);
        assert_eq!(rule_of(b"\xEF\xBB\xBF---\nkind: fact\n---\n"), Rule::Text);
        assert_eq!(
            rule_of(b"---\nkind: fact\ndomain: d\n---\n\xff"),
            Rule::Text
        );
        assert_eq!(
            rule_of(b"---\nkind: fact\ndomain: d\n---\na\0b"),
            Rule::Text
        );
        assert_eq!(rule_of(b"# no frontmatter\n"), Rule::Frontmatter);
        assert_eq!(rule_of(b"---\nkind: fact\ndomain: d\n"), Rule::Frontmatter);
        assert_eq!(rule_of(b"---\njust words\n---\n"), Rule::Frontmatter);
        assert_eq!(
            rule_of(b"---\nkind: fact\nkind: fact\ndomain: d\n---\n"),
            Rule::Frontmatter
        );
        assert_eq!(
            rule_of(b"---\nkind: \"open\ndomain: d\n---\n"),
            Rule::Frontmatter
        );
        assert_eq!(rule_of(b"---\ndomain: d\n---\n"), Rule::Kind);
        assert_eq!(rule_of(b"---\nkind: lesson\ndomain: d\n---\n"), Rule::Kind);
        assert_eq!(rule_of(b"---\nkind: fact\n---\n"), Rule::Domain);
        assert_eq!(
            rule_of(b"---\nkind: fact\ndomain: Not A Slug\n---\n"),
            Rule::Domain
        );
        // The word is what a report carries.
        assert_eq!(
            serde_json::to_string(&Rule::NotAFile).unwrap(),
            "\"not_a_file\""
        );
    }
}
