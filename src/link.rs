// SPDX-License-Identifier: GPL-3.0-or-later

//! Wires the synced content into the user's Claude configuration.
//!
//! # Why this exists
//!
//! `sync` puts the shared content in `~/.brainmaker/content`. Claude reads
//! `~/.claude`, and a project's own `.claude` directory only when that project
//! is the one open. The content ships a `.claude` directory of its own, so
//! without a bridge its skills and its session context load for one project
//! and for no other.
//!
//! `link` writes that bridge, and `unlink` removes it. Both are idempotent.
//!
//! # What it writes
//!
//! 1. One symbolic link per shipped skill, under `~/.claude/skills`. `sync`
//!    refreshes those links after its content step, so a release that adds or
//!    drops a skill takes effect without another `link`.
//! 2. A copy of this binary at `<root>/bin/brainmaker`, and a `SessionStart`
//!    hook in `~/.claude/settings.json` that runs it by that full path, as
//!    `sync --quiet --no-update-check` and as `session-context`. Claude Code
//!    starts the two commands together, and `session-context` waits for
//!    `sync`. The copy exists because nothing puts the binary on `PATH`, and
//!    because the archive it was unzipped from is meant to be deleted.
//! 3. A marked block in `~/.claude/CLAUDE.md` that names the content
//!    directory.
//! 4. The outbox directory under the root, owner-only, where Claude writes
//!    the notes that `sync` sends.
//! 5. On macOS, a `LaunchAgent` that runs `self-update` and then `sync` every
//!    hour, through the same program copy. [`crate::schedule`] says why and
//!    when it is left out.
//!
//! Every piece carries a marker, so `unlink` removes what `link` wrote and
//! leaves everything else alone. `link` never overwrites a file it did not
//! write: a skill name that already exists as a real directory is reported and
//! skipped.
//!
//! # The admin's install
//!
//! Before it writes anything, `link` asks the issuer whether the credential
//! may read the outbox and whether it may send notes; see
//! [`crate::auth::grants`]. A credential that reads and cannot send belongs to
//! the admin who collects the notes. For it, `link` writes the program copy and
//! an agent that runs `self-update` alone, and connects nothing to Claude: the
//! briefing is written for operators, and the admin's Claude must not take it
//! as its own. Any piece of the bridge that an earlier run wrote goes. The
//! admin needs no content directory, and gets no outbox.
//!
//! Every other credential gets the bridge, one with both scopes included, and
//! so does a run with no credential. A check that gets no clear answer stops
//! `link` before it changes anything, because a guess could connect the
//! admin's Claude.
//!
//! # What it deliberately leaves out
//!
//! The content also ships `PreToolUse`, `PostToolUse`, `PreCompact` and `Stop`
//! hooks. Those are written for the vault as a project, and at user scope they
//! would run on every tool call in every project. `link` installs the
//! `SessionStart` path only.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;

use crate::auth::{self, AuthError};
use crate::config::Config;
use crate::files::FileError;
use crate::outbox;
use crate::schedule::{self, Agents, Runs};

mod bridge;
mod briefing;
mod context;
mod files;
#[cfg(test)]
mod fixtures;
mod program;
mod settings;
mod skills;

pub use bridge::{Presence, bridge};
use briefing::write_briefing;
pub use context::{session_context, wait_for_sync};
use program::install_program;
pub use program::{command_prefix, copy_program, installed_program, same_file};
use settings::write_settings;
pub(crate) use skills::remove_link;
use skills::{link_skills, prune_skills, unlink_skills};

/// Marks every value this module writes into `settings.json`.
///
/// The hook commands carry it, so `unlink` can find them again after the user
/// has edited the file by hand.
const MARKER: &str = "brainmaker-link";

/// Opens the block this module writes into `CLAUDE.md`.
const BLOCK_START: &str = "<!-- brainmaker-link: start -->";

/// Longest chain of symbolic links that a write follows.
const MAX_LINKS: usize = 40;

/// Closes that block.
const BLOCK_END: &str = "<!-- brainmaker-link: end -->";

/// Why `link` or `unlink` stopped.
#[derive(Debug, Error)]
pub enum LinkError {
    #[error(
        "cannot learn from the issuer which role this credential holds, so link changed nothing"
    )]
    Role(#[source] AuthError),
    #[error("{} does not exist; run brainmaker sync first", path.display())]
    NoContent { path: PathBuf },
    #[error("cannot find the home directory")]
    NoHome,
    #[error("cannot find this program's own path")]
    OwnPath(#[source] io::Error),
    #[error("{} has no parent directory", path.display())]
    NoParent { path: PathBuf },
    #[error("{} has no file name", path.display())]
    NoFileName { path: PathBuf },
    #[error("the path {path:?} holds a control character, which a hook command cannot carry")]
    ControlCharacter { path: String },
    /// A file that exists and cannot be read is never taken as empty.
    #[error("cannot read {} as text, so it stays as it is", path.display())]
    NotText { path: PathBuf, source: io::Error },
    #[error("{} passes through more than {MAX_LINKS} symbolic links", path.display())]
    TooManyLinks { path: PathBuf },
    #[error("{} is not a JSON object", path.display())]
    NotAnObject {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("the \"hooks\" value in {} is not an object", path.display())]
    HooksNotAnObject { path: PathBuf },
    #[error("\"hooks.SessionStart\" in {} is not a list", path.display())]
    NotAList { path: PathBuf },
    #[error(
        "{} holds a damaged brainmaker block: {starts} start marker(s) and {ends} end \
         marker(s). Remove the lines that hold \"{MARKER}\" from the file by hand, then \
         run the command again",
        path.display()
    )]
    DamagedBlock {
        path: PathBuf,
        starts: usize,
        ends: usize,
    },
    #[cfg(windows)]
    #[error(
        "cannot link {} to {}. Windows grants this to an administrator, or to any user \
         with Developer Mode enabled",
        target.display(),
        skill.display()
    )]
    NotLinked {
        target: PathBuf,
        skill: PathBuf,
        source: io::Error,
    },
    /// An entry of a skills directory that the system could not list.
    #[error(transparent)]
    Entry(io::Error),
    #[error(transparent)]
    Json(serde_json::Error),
    #[error(transparent)]
    File(#[from] FileError),
}

/// What one run changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Skills newly linked.
    pub linked: Vec<String>,
    /// Skills already linked to the same target.
    pub unchanged: Vec<String>,
    /// Skills skipped, each with the reason.
    pub skipped: Vec<(String, String)>,
    /// Skills unlinked.
    pub removed: Vec<String>,
    /// True when `settings.json` changed.
    pub settings_changed: bool,
    /// True when `CLAUDE.md` changed.
    pub briefing_changed: bool,
    /// True when the `LaunchAgent`'s property list changed.
    pub agent_changed: bool,
}

impl Report {
    /// True when the run changed a file or a link.
    pub fn changed(&self) -> bool {
        self.settings_changed
            || self.briefing_changed
            || self.agent_changed
            || !self.linked.is_empty()
            || !self.removed.is_empty()
    }
}

/// The Claude configuration directory, `~/.claude`.
pub fn claude_dir() -> Result<PathBuf, LinkError> {
    let home = std::env::home_dir().ok_or(LinkError::NoHome)?;
    Ok(home.join(".claude"))
}

/// Writes the bridge, and the agent when `agents` names where it goes.
///
/// A credential that reads the outbox and cannot send notes gets the admin's
/// install instead; see the module documentation.
pub fn link(
    config: &Config,
    claude: &Path,
    agents: Option<&Agents>,
    log: &dyn Fn(&str),
) -> Result<Report, LinkError> {
    if collects_without_sending(config)? {
        let program = install_program(config)?;
        let prefix = command_prefix(&program, Some(config.root()))?;
        return link_admin(config, claude, agents, &prefix, log);
    }

    let content = config.content_dir();
    if !content.is_dir() {
        return Err(LinkError::NoContent { path: content });
    }

    let mut report = Report::default();
    outbox::ensure_dir(config)?;
    prune_skills(&content, claude, &mut report)?;
    link_skills(&content, claude, &mut report)?;
    let program = install_program(config)?;
    let prefix = command_prefix(&program, Some(config.root()))?;
    report.settings_changed = write_settings(claude, Some(&prefix))?;
    report.briefing_changed = write_briefing(&content, claude, Some(&prefix))?;
    if let Some(agents) = agents {
        report.agent_changed =
            schedule::install(agents, &prefix, config.root(), Runs::UpdateAndSync, log)?;
    }
    describe(&report, true, log);
    Ok(report)
}

/// Brings the skill links in line with the installed content.
///
/// A machine runs `link` once, and every release can add or drop a skill, so
/// `sync` calls this after its content step. It acts only where `link` wrote
/// the hook of this root: the admin's install has none, and must get no link.
pub fn refresh_skills(config: &Config, claude: &Path) -> Result<Report, LinkError> {
    let Ok(prefix) = command_prefix(&installed_program(config.root()), Some(config.root())) else {
        return Ok(Report::default());
    };
    if !bridge::hook_runs(claude, &prefix) {
        return Ok(Report::default());
    }
    // Another run that holds this lock is swapping the content and refreshes
    // the links itself. Without the lock, the swap could make every skill look
    // gone.
    let Some(_lock) = crate::lock::acquire(&config.lock_file(), Duration::ZERO)? else {
        return Ok(Report::default());
    };
    let content = config.content_dir();
    if !content.is_dir() {
        return Ok(Report::default());
    }
    let mut report = Report::default();
    prune_skills(&content, claude, &mut report)?;
    link_skills(&content, claude, &mut report)?;
    Ok(report)
}

/// True when the issuer lets this credential read the outbox and not send a
/// note: the admin who collects the notes.
///
/// The `outbox:write` request goes out only when `outbox:read` was granted, so
/// an operator's `link` asks the issuer once. Any failure but `invalid_scope`
/// is an error, and `link` then changes nothing.
fn collects_without_sending(config: &Config) -> Result<bool, LinkError> {
    let check = || -> Result<bool, AuthError> {
        Ok(auth::grants(config, auth::SCOPE_OUTBOX_READ)?
            && !auth::grants(config, auth::SCOPE_OUTBOX_WRITE)?)
    };
    check().map_err(LinkError::Role)
}

/// The admin's install: the agent that runs `self-update` alone, and no
/// bridge to Claude.
///
/// `prefix` names the program copy, which the caller made. Any skill link,
/// hook entry, or block that an earlier run wrote goes, because each one puts
/// the operator briefing in front of the admin's Claude.
fn link_admin(
    config: &Config,
    claude: &Path,
    agents: Option<&Agents>,
    prefix: &str,
    log: &dyn Fn(&str),
) -> Result<Report, LinkError> {
    log("This credential collects the notes and sends none, so link connects nothing to Claude.");
    let content = config.content_dir();
    let mut report = Report::default();
    unlink_skills(&content, claude, &mut report)?;
    report.settings_changed = write_settings(claude, None)?;
    report.briefing_changed = write_briefing(&content, claude, None)?;
    if report.changed() {
        describe(&report, false, log);
    }
    if let Some(agents) = agents {
        report.agent_changed =
            schedule::install(agents, prefix, config.root(), Runs::UpdateOnly, log)?;
        if report.agent_changed {
            log(&format!(
                "Wrote the hourly LaunchAgent {}, which runs self-update.",
                schedule::LABEL
            ));
        }
    }
    log(&format!(
        "Collect the notes with: {prefix} admin pull-outbox <DIR>"
    ));
    Ok(report)
}

/// Removes the bridge, and the agent when `agents` names where it is.
pub fn unlink(
    config: &Config,
    claude: &Path,
    agents: Option<&Agents>,
    log: &dyn Fn(&str),
) -> Result<Report, LinkError> {
    let report = remove_bridge(&config.content_dir(), claude, agents)?;
    describe(&report, false, log);
    Ok(report)
}

/// Removes the bridge to the content directory `content`, and prints nothing.
///
/// `uninstall` calls this rather than [`unlink`]: it reads no settings, so it
/// holds no [`Config`], and it reports the bridge together with the root.
pub fn remove_bridge(
    content: &Path,
    claude: &Path,
    agents: Option<&Agents>,
) -> Result<Report, LinkError> {
    let mut report = Report::default();
    // The agent goes first: it runs the program copy, which uninstall removes
    // next, and an hourly run in between would fail on the missing file.
    if let Some(agents) = agents {
        report.agent_changed = schedule::remove(agents)?;
    }
    unlink_skills(content, claude, &mut report)?;
    report.settings_changed = write_settings(claude, None)?;
    report.briefing_changed = write_briefing(content, claude, None)?;
    Ok(report)
}

/// Removes each piece of the bridge that can go, and returns the error of each
/// piece that stays. Prints nothing.
///
/// A removal order runs this in place of [`remove_bridge`]: nobody is there to
/// repair a file, and the content must go all the same. A damaged file stays
/// as it is, and the pieces after it still go. The `LaunchAgent` is not one of
/// the pieces, because the caller removes it last.
pub fn remove_bridge_pieces(content: &Path, claude: &Path) -> (Report, Vec<LinkError>) {
    let mut report = Report::default();
    let mut stayed = Vec::new();
    if let Err(error) = unlink_skills(content, claude, &mut report) {
        stayed.push(error);
    }
    match write_settings(claude, None) {
        Ok(changed) => report.settings_changed = changed,
        Err(error) => stayed.push(error),
    }
    match write_briefing(content, claude, None) {
        Ok(changed) => report.briefing_changed = changed,
        Err(error) => stayed.push(error),
    }
    (report, stayed)
}

/// Prints what the run changed.
///
/// `installing` picks the verb, so an unlink does not report that it wrote the
/// very things it removed.
pub fn describe(report: &Report, installing: bool, log: &dyn Fn(&str)) {
    let verb = if installing { "Wrote" } else { "Removed" };
    for name in &report.linked {
        log(&format!("Linked the skill {name}."));
    }
    for name in &report.removed {
        log(&format!("Unlinked the skill {name}."));
    }
    if !report.unchanged.is_empty() {
        log(&format!(
            "{} skill(s) were already linked.",
            report.unchanged.len()
        ));
    }
    for (name, reason) in &report.skipped {
        log(&format!("Skipped the skill {name}: {reason}."));
    }
    if report.settings_changed {
        log(&format!("{verb} the SessionStart hook in settings.json."));
    }
    if report.briefing_changed {
        log(&format!("{verb} the shared-content block in CLAUDE.md."));
    }
    if report.agent_changed {
        log(&format!(
            "{verb} the hourly LaunchAgent {}.",
            schedule::LABEL
        ));
    }
    if !report.changed() {
        log("Nothing to change.");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::fixtures::{content_with_skills, temp_dir};
    use super::*;
    use crate::testutil::{Route, Server};

    // ------------------------------------------------------------ roles ---

    const PREFIX: &str = "\"/opt/bm/bin/brainmaker\" --dir \"/opt/bm\"";

    fn quiet(_: &str) {}

    /// A token endpoint that grants `outbox:read` and `outbox:write`, or
    /// answers `invalid_scope`, as `read` and `write` say.
    fn issuer(read: bool, write: bool) -> Server {
        let answer = |scope: &str, granted: bool| {
            if granted {
                Route::token(scope, r#"{"access_token":"t","expires_in":600}"#)
            } else {
                Route::token(scope, r#"{"error":"invalid_scope"}"#).status(400)
            }
        };
        Server::start(vec![
            answer(auth::SCOPE_OUTBOX_READ, read),
            answer(auth::SCOPE_OUTBOX_WRITE, write),
        ])
    }

    fn scopes_asked(server: &Server) -> Vec<String> {
        server
            .received()
            .iter()
            .filter_map(|request| request.form("scope"))
            .collect()
    }

    #[test]
    fn a_credential_that_reads_and_cannot_send_is_the_admin() {
        let server = issuer(true, false);
        let base = temp_dir("role-admin");
        let config = Config::for_test_with_credentials(&base, &server.base(), &server.base());

        assert!(collects_without_sending(&config).unwrap());
        assert_eq!(scopes_asked(&server), ["outbox:read", "outbox:write"]);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn an_operator_credential_is_asked_once_and_gets_the_bridge() {
        let server = issuer(false, true);
        let base = temp_dir("role-operator");
        let config = Config::for_test_with_credentials(&base, &server.base(), &server.base());

        assert!(!collects_without_sending(&config).unwrap());
        assert_eq!(scopes_asked(&server), ["outbox:read"]);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_credential_with_both_scopes_gets_the_bridge() {
        let server = issuer(true, true);
        let base = temp_dir("role-both");
        let config = Config::for_test_with_credentials(&base, &server.base(), &server.base());

        assert!(!collects_without_sending(&config).unwrap());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_run_with_no_credential_gets_the_bridge_and_asks_nobody() {
        let server = issuer(true, false);
        let base = temp_dir("role-none");
        let config = Config::for_test(&base, &server.base());

        assert!(!collects_without_sending(&config).unwrap());
        assert_eq!(scopes_asked(&server), Vec::<String>::new());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_role_check_with_no_answer_changes_nothing() {
        let server = Server::start(vec![
            Route::token(auth::SCOPE_OUTBOX_READ, "the issuer is down").status(500),
        ]);
        let base = temp_dir("role-down");
        let config = Config::for_test_with_credentials(&base, &server.base(), &server.base());
        let claude = base.join("claude");
        let agents = Agents::unloaded(&base.join("LaunchAgents"));

        let error = link(&config, &claude, Some(&agents), &quiet).unwrap_err();

        assert!(
            error.to_string().contains("so link changed nothing"),
            "{error}"
        );
        assert!(!claude.exists());
        assert!(!agents.plist().exists());
        assert!(!installed_program(config.root()).exists());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_admin_install_removes_the_bridge_and_writes_an_update_agent() {
        let base = temp_dir("admin-install");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        let content = config.content_dir();
        let claude = base.join("claude");
        let agents = Agents::unloaded(&base.join("LaunchAgents"));
        // An earlier link, with an operator's credential, wrote the bridge.
        content_with_skills(&content, &["query"]);
        link_skills(&content, &claude, &mut Report::default()).unwrap();
        write_settings(&claude, Some(PREFIX)).unwrap();
        write_briefing(&content, &claude, Some(PREFIX)).unwrap();

        let report = link_admin(&config, &claude, Some(&agents), PREFIX, &quiet).unwrap();

        assert_eq!(report.removed, vec!["query".to_string()]);
        assert!(report.settings_changed && report.briefing_changed && report.agent_changed);
        assert!(fs::symlink_metadata(claude.join("skills").join("query")).is_err());
        let settings = fs::read_to_string(claude.join("settings.json")).unwrap();
        assert!(!settings.contains(MARKER), "{settings}");
        assert!(!claude.join("CLAUDE.md").exists());
        let agent = fs::read_to_string(agents.plist()).unwrap();
        assert!(
            agent.contains(&format!("{PREFIX} self-update --quiet")),
            "{agent}"
        );
        assert!(!agent.contains(" sync "), "{agent}");
        assert!(!config.outbox_dir().exists());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_refresh_links_a_new_skill_and_drops_a_removed_one() {
        let base = temp_dir("refresh-links");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        let claude = base.join("claude");
        let content = config.content_dir();
        let prefix =
            command_prefix(&installed_program(config.root()), Some(config.root())).unwrap();
        content_with_skills(&content, &["query", "today"]);
        write_settings(&claude, Some(&prefix)).unwrap();
        link_skills(&content, &claude, &mut Report::default()).unwrap();
        fs::remove_dir_all(content.join(".claude").join("skills").join("today")).unwrap();
        content_with_skills(&content, &["new"]);

        let report = refresh_skills(&config, &claude).unwrap();

        assert_eq!(report.linked, vec!["new".to_string()]);
        assert_eq!(report.unchanged, vec!["query".to_string()]);
        assert_eq!(report.removed, vec!["today".to_string()]);
        assert!(claude.join("skills").join("new").join("SKILL.md").is_file());
        assert!(
            claude
                .join("skills")
                .join("query")
                .join("SKILL.md")
                .is_file()
        );
        assert!(fs::symlink_metadata(claude.join("skills").join("today")).is_err());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_refresh_changes_nothing_without_the_hook_of_this_root() {
        let base = temp_dir("refresh-no-hook");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        let claude = base.join("claude");
        let content = config.content_dir();
        content_with_skills(&content, &["query"]);

        let report = refresh_skills(&config, &claude).unwrap();
        assert_eq!(report, Report::default());
        assert!(!claude.join("skills").exists());

        let other = base.join("other");
        let prefix = command_prefix(&installed_program(&other), Some(&other)).unwrap();
        write_settings(&claude, Some(&prefix)).unwrap();
        let report = refresh_skills(&config, &claude).unwrap();
        assert_eq!(report, Report::default());
        assert!(!claude.join("skills").exists());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_refresh_changes_nothing_while_another_run_holds_the_install_lock() {
        let base = temp_dir("refresh-locked");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        let claude = base.join("claude");
        let content = config.content_dir();
        let prefix =
            command_prefix(&installed_program(config.root()), Some(config.root())).unwrap();
        content_with_skills(&content, &["query", "today"]);
        write_settings(&claude, Some(&prefix)).unwrap();
        link_skills(&content, &claude, &mut Report::default()).unwrap();
        fs::remove_dir_all(content.join(".claude").join("skills").join("today")).unwrap();
        content_with_skills(&content, &["new"]);
        let held = crate::lock::acquire(&config.lock_file(), Duration::ZERO)
            .unwrap()
            .unwrap();

        let report = refresh_skills(&config, &claude).unwrap();

        assert_eq!(report, Report::default());
        assert!(fs::symlink_metadata(claude.join("skills").join("new")).is_err());
        assert!(fs::symlink_metadata(claude.join("skills").join("today")).is_ok());
        drop(held);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn the_admin_install_needs_no_content_and_touches_no_claude_file() {
        let base = temp_dir("admin-empty");
        let config = Config::for_test(&base, "http://127.0.0.1:9");
        let claude = base.join("claude");
        let agents = Agents::unloaded(&base.join("LaunchAgents"));

        let report = link_admin(&config, &claude, Some(&agents), PREFIX, &quiet).unwrap();

        assert!(report.agent_changed);
        assert!(!report.settings_changed && !report.briefing_changed);
        assert!(!claude.exists());
        assert!(!config.content_dir().exists());
        let again = link_admin(&config, &claude, Some(&agents), PREFIX, &quiet).unwrap();
        assert!(!again.changed(), "a second run changes nothing");
        fs::remove_dir_all(&base).ok();
    }
}
