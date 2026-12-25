// SPDX-License-Identifier: GPL-3.0-or-later

//! Push: sending the notes the server accepts, refusing local ones, moving
//! each file to sent/ or rejected/, and recording the last push.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::counts::notes_in;
use super::note::{Note, Rule, check_note, validate_name};
use super::{OutboxError, ensure_dir, write_atomic};
use crate::auth;
use crate::cause::{self, Cause, Failure, chain};
use crate::config::{Config, MAX_NOTE_BYTES};
use crate::files::{FileContext, FileError};
use crate::lock;
use crate::remote;

/// How long a file must stay unchanged before push sends it.
pub const SETTLE_TIME: Duration = Duration::from_mins(1);

/// What `push.json` records: the last push that sent a note.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushState {
    pub last_push_at_unix: u64,
    pub last_push_notes: u64,
}

/// Reads `push.json`. A missing or damaged file reads as no push.
pub fn read_push_state(config: &Config) -> Option<PushState> {
    let text = fs::read_to_string(config.push_state_file()).ok()?;
    serde_json::from_str(&text).ok()
}

/// What one push did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pushed {
    /// Where each note that the server holds now went, in the order sent.
    pub sent: Vec<PathBuf>,
    /// Each note that moved to `rejected/`.
    pub rejected: Vec<Rejected>,
    /// Notes left for the next run, because they changed in the last 60
    /// seconds.
    pub settling: usize,
    /// Why the run stopped with notes still waiting, or the first file error
    /// when a note could not be moved out of the outbox.
    pub stopped: Option<String>,
    /// The cause of that stop as a word, for the diagnostic report.
    pub failure: Option<Failure>,
    /// True when another run held the push lock, so this one did nothing.
    pub busy: bool,
}

/// One note that moved to `rejected/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub name: String,
    /// The reason as a person reads it. It can quote the note, so it stays on
    /// this machine.
    pub reason: String,
    /// The rule that the note broke.
    pub rule: Rule,
}

/// One note that passed every check here, ready to send.
struct Ready {
    name: String,
    path: PathBuf,
    modified: SystemTime,
    meta: fs::Metadata,
    bytes: Vec<u8>,
    note: Note,
}

/// What is at the path of a note now, after its request.
enum Now {
    /// The file that was sent.
    Sent,
    /// Another file, or the same one with a change. It was not sent.
    Changed,
    Gone,
}

/// What the checks here decided about one file.
enum Checked {
    Ready(Box<Ready>),
    /// Changed in the last 60 seconds.
    Settling,
    /// Broke this rule, for this reason.
    Refused(Rule, String),
    /// Went away after the listing, as a file that Claude renamed does.
    Gone,
}

/// Sends the notes in the outbox, oldest first.
///
/// No request leaves this function when no note is ready: an empty outbox
/// asks the issuer for nothing. A failure of the server, or of the issuer,
/// keeps every note that was not sent, and stops the run with a reason in
/// [`Pushed::stopped`]. A file error on one note is kept in [`Pushed::stopped`]
/// and does not stop the other notes.
pub fn push(config: &Config, log: &dyn Fn(&str)) -> Result<Pushed, OutboxError> {
    let mut pushed = Pushed::default();
    ensure_dir(config)?;
    let Some(_lock) = lock::acquire(&config.outbox_lock_file(), Duration::ZERO)? else {
        pushed.busy = true;
        return Ok(pushed);
    };

    let now = SystemTime::now();
    let mut ready = Vec::new();
    for (name, path) in notes_in(&config.outbox_dir()) {
        match check(&name, &path, now) {
            Checked::Ready(note) => ready.push(*note),
            Checked::Settling => pushed.settling += 1,
            Checked::Gone => {}
            Checked::Refused(rule, reason) => {
                reject(
                    config,
                    &path,
                    Rejected { name, reason, rule },
                    &mut pushed,
                    log,
                );
            }
        }
    }
    if ready.is_empty() {
        return Ok(pushed);
    }

    let token = match auth::bearer(config, auth::SCOPE_OUTBOX_WRITE) {
        Ok(token) => token,
        Err(error) if error.is_invalid_scope() => {
            pushed.stopped = Some(format!(
                "the issuer does not grant this client the scope {}, so {} note(s) stay in {}",
                auth::SCOPE_OUTBOX_WRITE,
                ready.len(),
                config.outbox_dir().display()
            ));
            pushed.failure = Some(Failure::new(Cause::Scope));
            return Ok(pushed);
        }
        Err(error) => {
            let text = chain(&error);
            pushed.stopped = Some(format!("cannot get a token to send the notes: {text}"));
            pushed.failure = Some(cause::of(&error));
            return Ok(pushed);
        }
    };

    ready.sort_by(|a, b| (a.modified, &a.name).cmp(&(b.modified, &b.name)));
    let total = ready.len();
    for (index, note) in ready.into_iter().enumerate() {
        let answer = match remote::post_note(config, &note.name, &note.bytes, token.as_deref()) {
            Ok(answer) => answer,
            Err(error) => {
                pushed.stopped = Some(format!(
                    "{}; {} note(s) stay in the outbox",
                    chain(&error),
                    total - index
                ));
                pushed.failure = Some(cause::of(&error));
                break;
            }
        };
        let month = received_month(&answer.body);
        match answer.status {
            // A proxy can answer 200 for a server that never saw the note. The
            // next note would meet the same answer, so the run stops.
            status @ (200 | 201) if month.is_none() => {
                pushed.stopped = Some(format!(
                    "the server answered HTTP {status} and did not say when it received the \
                     note, so nothing proves that it holds the note; {} note(s) stay in the outbox",
                    total - index
                ));
                pushed.failure = Some(Failure::new(Cause::Other));
                break;
            }
            200 | 201 | 400 | 413 => {
                apply_answer(config, note, &answer, month, &mut pushed, log);
            }
            status => {
                pushed.stopped = Some(format!(
                    "{}; {} note(s) stay in the outbox",
                    refusal(status, &answer.body),
                    total - index
                ));
                pushed.failure = Some(Failure {
                    cause: Cause::Http,
                    status: Some(status),
                });
                break;
            }
        }
    }

    if !pushed.sent.is_empty() {
        write_push_state(config, pushed.sent.len())?;
    }
    Ok(pushed)
}

/// Checks whether the path still holds the exact file that was sent.
fn at_path_now(note: &Ready) -> Now {
    let meta = match fs::symlink_metadata(&note.path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Now::Gone,
        Err(_) => return Now::Changed,
    };
    if meta.is_file() && same_file(&note.meta, &meta) && same_version(&note.meta, &meta) {
        Now::Sent
    } else {
        Now::Changed
    }
}

/// Files one note for a `200`, `201`, `400`, or `413` server answer, only when
/// the path still holds the exact file that was sent.
///
/// `month` is what [`received_month`] read in the answer. The caller stops the
/// run on a `200` or a `201` without one, so such an answer moves nothing here.
fn apply_answer(
    config: &Config,
    note: Ready,
    answer: &remote::Answer,
    month: Option<String>,
    pushed: &mut Pushed,
    log: &dyn Fn(&str),
) {
    match at_path_now(&note) {
        Now::Sent => {}
        Now::Changed => {
            pushed.settling += 1;
            log(&format!(
                "The note {} changed while it was sent, so the new text waits for the next run.",
                note.name
            ));
            return;
        }
        Now::Gone => {
            log(&format!("The note {} is gone from the outbox.", note.name));
            return;
        }
    }
    match (answer.status, month) {
        (200 | 201, Some(month)) => {
            match move_unique(&note.path, &config.sent_dir().join(month), &note.name) {
                Ok(dest) => {
                    log(&format!(
                        "Sent {} ({}, {}).",
                        note.name, note.note.kind, note.note.domain
                    ));
                    pushed.sent.push(dest);
                }
                Err(error) => {
                    keep_first(pushed, &note.name, &OutboxError::from(error));
                }
            }
        }
        (400 | 413, _) => {
            let reason = format!(
                "the server refused the note with HTTP {}: {}",
                answer.status,
                remote::message_from_body(&answer.body)
                    .unwrap_or_else(|| "no reason given".to_string())
            );
            reject(
                config,
                &note.path,
                Rejected {
                    name: note.name,
                    reason,
                    rule: Rule::Server,
                },
                pushed,
                log,
            );
        }
        _ => {}
    }
}

/// Keeps the first file error of the run, and lets the run go on: one file that
/// cannot be moved must not hold back the others.
fn keep_first(pushed: &mut Pushed, name: &str, error: &OutboxError) {
    if pushed.stopped.is_none() {
        pushed.stopped = Some(format!(
            "cannot move the note {name} out of the outbox: {}",
            chain(error)
        ));
        pushed.failure = Some(cause::of(error));
    }
}

/// Applies the checks of this side to one outbox entry.
fn check(name: &str, path: &Path, now: SystemTime) -> Checked {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Checked::Gone,
        Err(error) => {
            return Checked::Refused(Rule::Unreadable, format!("cannot read the file: {error}"));
        }
    };
    let modified = meta.modified().unwrap_or(now);
    // A time in the future also waits: its age is not known.
    let settled = now
        .duration_since(modified)
        .is_ok_and(|age| age >= SETTLE_TIME);
    // Only a regular file waits. Any other entry is refused at once.
    if meta.is_file() && !settled {
        return Checked::Settling;
    }
    inspect(name, path, meta, modified)
}

/// Applies every check except the wait to the entry that `meta` describes,
/// which the caller read without following a link.
fn inspect(name: &str, path: &Path, meta: fs::Metadata, modified: SystemTime) -> Checked {
    if meta.file_type().is_symlink() {
        return Checked::Refused(
            Rule::Symlink,
            "the entry is a symbolic link, and push sends regular files only".to_string(),
        );
    }
    if !meta.is_file() {
        return Checked::Refused(
            Rule::NotAFile,
            "the entry is not a regular file".to_string(),
        );
    }
    if let Err(reason) = validate_name(name) {
        return Checked::Refused(Rule::Name, reason);
    }
    let bytes = match read_capped(path, &meta) {
        Ok(Capped::Bytes(bytes)) => bytes,
        Ok(Capped::TooLarge) => {
            return Checked::Refused(
                Rule::Size,
                format!("the note is larger than the limit of {MAX_NOTE_BYTES} bytes"),
            );
        }
        Ok(Capped::Changed) => return Checked::Settling,
        Ok(Capped::Gone) => return Checked::Gone,
        Err(reason) => return Checked::Refused(Rule::Unreadable, reason),
    };
    match check_note(&bytes) {
        Ok(note) => Checked::Ready(Box::new(Ready {
            name: name.to_string(),
            path: path.to_path_buf(),
            modified,
            meta,
            bytes,
            note,
        })),
        Err(broken) => Checked::Refused(broken.rule, broken.reason),
    }
}

/// What the checks here say now about a note in `rejected/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The note holds nothing but white space.
    Empty,
    /// The note breaks this rule.
    Broken(Rule),
    /// The note passes every check here, so the server refused it, or someone
    /// corrected it in place.
    Unknown,
}

/// Checks a rejected note again, and reads nothing of its reason file.
///
/// The reason is text that can quote the note or the server, and the file can
/// be missing. The note itself gives the same answer as a word.
pub fn fault(name: &str, path: &Path) -> Fault {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Fault::Broken(Rule::Unreadable);
    };
    if meta.is_file()
        && let Ok(Capped::Bytes(bytes)) = read_capped(path, &meta)
        && bytes.trim_ascii().is_empty()
    {
        return Fault::Empty;
    }
    match inspect(name, path, meta, UNIX_EPOCH) {
        Checked::Ready(_) => Fault::Unknown,
        Checked::Refused(rule, _) => Fault::Broken(rule),
        Checked::Settling | Checked::Gone => Fault::Broken(Rule::Unreadable),
    }
}

/// What [`read_capped`] found.
enum Capped {
    Bytes(Vec<u8>),
    TooLarge,
    Changed,
    Gone,
}

/// Reads a note of at most [`MAX_NOTE_BYTES`] bytes.
///
/// The open follows no link that appeared after the check: the file handle
/// must be the same regular file that `before` describes, and its length and
/// modification time must still match `before` after the read.
fn read_capped(path: &Path, before: &fs::Metadata) -> Result<Capped, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Capped::Gone),
        Err(error) => return Err(format!("cannot open the file: {error}")),
    };
    let opened = file
        .metadata()
        .map_err(|error| format!("cannot read the file: {error}"))?;
    if !opened.is_file() || !same_file(before, &opened) {
        return Ok(Capped::Changed);
    }
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_NOTE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read the file: {error}"))?;
    let after = file
        .metadata()
        .map_err(|error| format!("cannot read the file: {error}"))?;
    if !same_version(before, &after) {
        return Ok(Capped::Changed);
    }
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Ok(Capped::TooLarge);
    }
    Ok(Capped::Bytes(bytes))
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    same_version(a, b)
}

fn same_version(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// The directory name under `sent/`: the first 7 characters of the
/// `received_at` that the server returned, when they read `YYYY-MM`.
///
/// The value reaches a path, and it is the proof that the server holds the
/// note, so anything else gives `None`.
fn received_month(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Received {
        received_at: String,
    }
    let parsed: Received = serde_json::from_str(body).ok()?;
    let month = parsed.received_at.get(..7)?;
    let is_month = month.bytes().enumerate().all(|(i, b)| {
        if i == 4 {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }
    });
    is_month.then(|| month.to_string())
}

/// The notice for a status that keeps the note.
fn refusal(status: u16, body: &str) -> String {
    let message = remote::message_from_body(body).map_or_default(|message| format!(": {message}"));
    match status {
        401 => format!("the server refused the token with HTTP 401{message}"),
        403 => format!("the server refused the note with HTTP 403{message}"),
        404 => format!("the server answered HTTP 404, so it has no outbox route yet{message}"),
        429 => format!("the server limits the notes, HTTP 429{message}"),
        _ => format!("the server answered HTTP {status}{message}"),
    }
}

/// Moves a note to `rejected/`, writes the reason beside it, and records the
/// rejection in `pushed`.
///
/// A failure to move the note is kept in `pushed` and stops nothing. A failure
/// to write `<name>.reason.txt` after the note moved still counts the
/// rejection, because the note is already in `rejected/`.
fn reject(
    config: &Config,
    path: &Path,
    rejected: Rejected,
    pushed: &mut Pushed,
    log: &dyn Fn(&str),
) {
    let dest = match move_unique(path, &config.rejected_dir(), &rejected.name) {
        Ok(dest) => dest,
        Err(error) => {
            keep_first(pushed, &rejected.name, &OutboxError::from(error));
            return;
        }
    };
    log(&format!("Rejected {}: {}", rejected.name, rejected.reason));
    if let Err(error) = write_reason(&dest, &rejected.reason) {
        keep_first(pushed, &rejected.name, &error);
    }
    pushed.rejected.push(rejected);
}

/// Writes `<name>.reason.txt` beside a note that already moved to `rejected/`.
fn write_reason(dest: &Path, reason: &str) -> Result<(), OutboxError> {
    let file_name = dest
        .file_name()
        .ok_or(OutboxError::NoFileName)?
        .to_string_lossy()
        .into_owned();
    let reason_file = dest.with_file_name(format!("{file_name}.reason.txt"));
    fs::write(&reason_file, format!("{}\n", remote::printable(reason)))
        .at("write", &reason_file)?;
    Ok(())
}

/// Moves `from` into `dir` under `name`, or under `name` with `-2`, `-3`, and
/// so on before `.md` when that name is taken. Returns the new path.
///
/// A symbolic link moves as a link: the file it names stays where it is.
fn move_unique(from: &Path, dir: &Path, name: &str) -> Result<PathBuf, FileError> {
    fs::create_dir_all(dir).at("create the directory", dir)?;
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let mut dest = dir.join(name);
    let mut number = 2;
    while fs::symlink_metadata(&dest).is_ok() {
        dest = dir.join(format!("{stem}-{number}.md"));
        number += 1;
    }
    fs::rename(from, &dest).between("move", from, &dest)?;
    Ok(dest)
}

/// Writes `push.json` through a temporary file and a rename.
fn write_push_state(config: &Config, notes: usize) -> Result<(), OutboxError> {
    let state = PushState {
        last_push_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        last_push_notes: notes as u64,
    };
    let text = serde_json::to_string_pretty(&state).map_err(OutboxError::PushState)?;
    write_atomic(&config.push_state_file(), text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::counts::{Counts, counts};
    use crate::outbox::fixtures::{NOTE, config_for, old, write_note};
    use crate::outbox::temporary_path;
    use crate::testutil::{Route, Server, temp_dir};

    /// A token route for each scope, and `routes` after them.
    fn server_with(write_token: Route, routes: Vec<Route>) -> Server {
        let mut all = vec![
            Route::token("sync", r#"{"access_token":"sync-token"}"#),
            write_token,
        ];
        all.extend(routes);
        Server::start(all)
    }

    fn write_token() -> Route {
        Route::token("outbox:write", r#"{"access_token":"write-token"}"#)
    }

    fn stored(received_at: &str) -> String {
        format!(
            r#"{{"id":"5b1c","sha256":"ab","operator":"operator-one","received_at":"{received_at}","duplicate":false}}"#
        )
    }

    fn quiet(_: &str) {}

    #[test]
    fn an_empty_outbox_makes_no_request() {
        let server = server_with(write_token(), Vec::new());
        let (dir, config) = config_for(&server, "outbox-empty");

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed, Pushed::default());
        assert!(server.received().is_empty(), "push asked the server");
        assert!(config.outbox_dir().is_dir(), "push creates the outbox");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stored_note_moves_to_the_month_the_server_names() {
        let server = server_with(
            write_token(),
            vec![
                Route::post(
                    "/outbox/2026-09-30-a.md",
                    stored("2026-10-01T00:30:00+02:00"),
                )
                .status(201),
                Route::post(
                    "/outbox/2026-09-29-b.md",
                    stored("2026-09-29T23:10:00+02:00"),
                ),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-sent");
        // b is older, so it goes first.
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());
        write_note(
            &config,
            "2026-09-29-b.md",
            NOTE.as_bytes(),
            Duration::from_mins(10),
        );

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(
            pushed.sent,
            vec![
                config.sent_dir().join("2026-09").join("2026-09-29-b.md"),
                config.sent_dir().join("2026-10").join("2026-09-30-a.md"),
            ]
        );
        assert!(pushed.sent.iter().all(|path| path.is_file()));
        assert_eq!(counts(&config), Counts::default());
        let posts: Vec<_> = server
            .received()
            .into_iter()
            .filter(|r| r.path.starts_with("/outbox/"))
            .collect();
        assert_eq!(posts[0].path, "/outbox/2026-09-29-b.md");
        assert_eq!(posts[0].header("authorization"), Some("Bearer write-token"));
        assert_eq!(posts[0].body, NOTE.as_bytes());
        let state = read_push_state(&config).unwrap();
        assert_eq!(state.last_push_notes, 2);
        assert!(!temporary_path(&config.push_state_file()).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_taken_in_sent_gets_a_number() {
        let server = server_with(
            write_token(),
            vec![Route::post(
                "/outbox/2026-09-30-a.md",
                stored("2026-09-30T10:00:00+02:00"),
            )],
        );
        let (dir, config) = config_for(&server, "outbox-numbered");
        let month = config.sent_dir().join("2026-09");
        fs::create_dir_all(&month).unwrap();
        fs::write(month.join("2026-09-30-a.md"), "earlier").unwrap();
        fs::write(month.join("2026-09-30-a-2.md"), "earlier too").unwrap();
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.sent, vec![month.join("2026-09-30-a-3.md")]);
        assert_eq!(
            fs::read_to_string(month.join("2026-09-30-a.md")).unwrap(),
            "earlier"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refused_note_moves_to_rejected_with_the_reason() {
        let server = server_with(
            write_token(),
            vec![
                Route::post(
                    "/outbox/2026-09-30-a.md",
                    r#"{"error":"the kind \"facts\" is not one of fact"}"#,
                )
                .status(400),
                Route::post(
                    "/outbox/2026-09-30-b.md",
                    r#"{"error":"the note is larger"}"#,
                )
                .status(413),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-refused");
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());
        write_note(&config, "2026-09-30-b.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.sent, Vec::<PathBuf>::new());
        assert_eq!(pushed.rejected.len(), 2);
        let reason =
            fs::read_to_string(config.rejected_dir().join("2026-09-30-a.md.reason.txt")).unwrap();
        assert!(reason.contains("HTTP 400"), "got {reason}");
        assert!(reason.contains("is not one of fact"), "got {reason}");
        assert!(config.rejected_dir().join("2026-09-30-b.md").is_file());
        assert_eq!(
            counts(&config),
            Counts {
                waiting: 0,
                rejected: 2
            }
        );
        assert!(read_push_state(&config).is_none(), "nothing was sent");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_note_that_breaks_a_rule_here_never_leaves() {
        let server = server_with(write_token(), Vec::new());
        let (dir, config) = config_for(&server, "outbox-local-rule");
        write_note(&config, "2026-09-30-Note.md", NOTE.as_bytes(), old());
        write_note(&config, "2026-09-30-bad.md", b"no frontmatter", old());
        let big = format!(
            "{NOTE}{}",
            "x".repeat(usize::try_from(MAX_NOTE_BYTES).unwrap())
        );
        write_note(&config, "2026-09-30-big.md", big.as_bytes(), old());
        // Not a note at all: ignored.
        write_note(&config, "notes.txt", b"x", old());
        write_note(&config, ".2026-09-30-hidden.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.rejected.len(), 3, "got {:?}", pushed.rejected);
        assert!(
            server.received().is_empty(),
            "a rejected note asks for no token"
        );
        let reason =
            fs::read_to_string(config.rejected_dir().join("2026-09-30-big.md.reason.txt")).unwrap();
        assert!(reason.contains("larger than the limit"), "got {reason}");
        assert!(config.outbox_dir().join("notes.txt").is_file());
        assert!(config.outbox_dir().join(".2026-09-30-hidden.md").is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_is_refused_and_its_target_stays_unsent() {
        let server = server_with(write_token(), Vec::new());
        let (dir, config) = config_for(&server, "outbox-link");
        fs::create_dir_all(config.outbox_dir()).unwrap();
        let secret = dir.join("secret.md");
        fs::write(&secret, NOTE).unwrap();
        let link = config.outbox_dir().join("2026-09-30-link.md");
        std::os::unix::fs::symlink(&secret, &link).unwrap();

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.rejected.len(), 1);
        assert!(pushed.rejected[0].reason.contains("symbolic link"));
        assert_eq!(pushed.rejected[0].rule, Rule::Symlink);
        assert!(server.received().is_empty(), "nothing was sent");
        let moved = config.rejected_dir().join("2026-09-30-link.md");
        assert!(
            fs::symlink_metadata(&moved)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(&secret).unwrap(),
            NOTE,
            "the target stays"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_note_younger_than_a_minute_waits() {
        let server = server_with(write_token(), Vec::new());
        let (dir, config) = config_for(&server, "outbox-young");
        write_note(
            &config,
            "2026-09-30-a.md",
            NOTE.as_bytes(),
            Duration::from_secs(5),
        );

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.settling, 1);
        assert_eq!(server.received(), Vec::<crate::testutil::Received>::new());
        assert!(config.outbox_dir().join("2026-09-30-a.md").is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_status_that_keeps_the_note_stops_the_run() {
        for (status, needle) in [
            (401, "HTTP 401"),
            (403, "not registered"),
            (404, "no outbox route"),
            (429, "limits the notes"),
            (500, "HTTP 500"),
        ] {
            let server = server_with(
                write_token(),
                vec![
                    Route::post("/outbox/2026-09-29-a.md", r#"{"error":"not registered"}"#)
                        .status(status),
                ],
            );
            let (dir, config) = config_for(&server, "outbox-kept");
            write_note(
                &config,
                "2026-09-29-a.md",
                NOTE.as_bytes(),
                Duration::from_mins(10),
            );
            write_note(&config, "2026-09-30-b.md", NOTE.as_bytes(), old());

            let pushed = push(&config, &quiet).unwrap();

            let stopped = pushed.stopped.expect("the run stopped");
            assert!(stopped.contains(needle), "{status}: got {stopped}");
            assert!(
                stopped.contains("2 note(s) stay"),
                "{status}: got {stopped}"
            );
            assert_eq!(counts(&config).waiting, 2, "{status}: the notes stay");
            let posts = server
                .received()
                .iter()
                .filter(|r| r.path.starts_with("/outbox/"))
                .count();
            assert_eq!(posts, 1, "{status}: the run stops at the first");
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_success_without_received_at_keeps_the_note_and_stops() {
        let server = server_with(
            write_token(),
            vec![
                Route::post("/outbox/2026-09-29-a.md", "<html>maintenance</html>"),
                Route::post(
                    "/outbox/2026-09-30-b.md",
                    stored("2026-09-30T10:00:00+02:00"),
                ),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-unproven");
        write_note(
            &config,
            "2026-09-29-a.md",
            NOTE.as_bytes(),
            Duration::from_mins(10),
        );
        write_note(&config, "2026-09-30-b.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        let stopped = pushed.stopped.expect("the run stopped");
        assert!(stopped.contains("HTTP 200"), "got {stopped}");
        assert!(stopped.contains("2 note(s) stay"), "got {stopped}");
        assert_eq!(pushed.failure, Some(Failure::new(Cause::Other)));
        assert_eq!(counts(&config).waiting, 2, "the notes stay");
        assert!(!config.sent_dir().exists(), "nothing counts as sent");
        let posts = server
            .received()
            .iter()
            .filter(|r| r.path.starts_with("/outbox/"))
            .count();
        assert_eq!(posts, 1, "the run stops at the first");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_redirect_never_files_a_note_as_sent() {
        let server = server_with(
            write_token(),
            vec![
                Route::post("/outbox/2026-09-30-a.md", "")
                    .status(302)
                    .header("Location", "/maintenance"),
                Route::get("/maintenance", stored("2026-09-30T10:00:00+02:00")),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-redirect");
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(counts(&config).waiting, 1, "the note stays");
        assert_eq!(
            pushed.failure,
            Some(Failure {
                cause: Cause::Http,
                status: Some(302),
            })
        );
        assert!(
            server.received().iter().all(|r| r.path != "/maintenance"),
            "the redirect is not followed"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreachable_server_keeps_the_note() {
        let server = server_with(write_token(), Vec::new());
        let dir = temp_dir("outbox-unreachable");
        // The token comes from the live server, the note goes nowhere.
        let config = Config::for_test_with_credentials(
            &dir,
            &crate::testutil::closed_port_base(),
            &server.base(),
        );
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert!(pushed.stopped.is_some());
        assert_eq!(counts(&config).waiting, 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_issuer_without_the_write_scope_keeps_the_notes() {
        let server = server_with(
            Route::token("outbox:write", r#"{"error":"invalid_scope"}"#).status(400),
            Vec::new(),
        );
        let (dir, config) = config_for(&server, "outbox-scope");
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        let stopped = pushed.stopped.unwrap();
        assert!(stopped.contains("does not grant"), "got {stopped}");
        assert!(stopped.contains("outbox:write"), "got {stopped}");
        assert_eq!(counts(&config).waiting, 1);
        assert_eq!(
            server.received()[0].form("scope").as_deref(),
            Some("outbox:write")
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_held_lock_skips_the_run() {
        let server = server_with(write_token(), Vec::new());
        let (dir, config) = config_for(&server, "outbox-lock");
        write_note(&config, "2026-09-30-a.md", NOTE.as_bytes(), old());
        let held = lock::acquire(&config.outbox_lock_file(), Duration::ZERO)
            .unwrap()
            .unwrap();

        let pushed = push(&config, &quiet).unwrap();

        assert!(pushed.busy);
        assert_eq!(server.received(), Vec::<crate::testutil::Received>::new());
        assert_eq!(counts(&config).waiting, 1);
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_note_that_went_away_after_the_listing_is_skipped() {
        let dir = temp_dir("outbox-gone");
        let gone = dir.join("2026-09-30-a.md");
        assert!(matches!(
            check("2026-09-30-a.md", &gone, SystemTime::now()),
            Checked::Gone
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_received_at_of_another_shape_gives_no_month() {
        assert_eq!(
            received_month(&stored("2026-09-30T10:00:00+02:00")).as_deref(),
            Some("2026-09")
        );
        assert_eq!(received_month(&stored("../../etc")), None);
        assert_eq!(received_month(&stored("2026/09")), None);
        assert_eq!(received_month("not json"), None);
    }

    #[test]
    fn a_corrected_note_goes_back_under_the_name_it_had() {
        let server = server_with(
            write_token(),
            vec![
                Route::post(
                    "/outbox/2026-09-30-a.md",
                    stored("2026-10-01T00:30:00+02:00"),
                )
                .status(201),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-corrected");
        let name = "2026-09-30-a.md";
        let bad: &[u8] = b"---\ndomain: billing\n---\n\n# Broken\n";
        write_note(&config, name, bad, old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.rejected.len(), 1, "got {:?}", pushed.rejected);
        assert_eq!(pushed.rejected[0].rule, Rule::Kind);
        let rejected_note = config.rejected_dir().join(name);
        let reason_file = config.rejected_dir().join(format!("{name}.reason.txt"));
        assert!(rejected_note.is_file());
        assert!(reason_file.is_file());

        let corrected: &[u8] = b"---\nkind: fact\ndomain: billing\n---\n\n# Corrected\n";
        write_note(&config, name, corrected, Duration::from_secs(5));

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.settling, 1);
        assert_eq!(pushed.sent, Vec::<PathBuf>::new());
        assert!(server.received().is_empty(), "a settling note asks nothing");

        let path = config.outbox_dir().join(name);
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - old()).unwrap();

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(
            pushed.sent,
            vec![config.sent_dir().join("2026-10").join(name)]
        );
        let posts: Vec<_> = server
            .received()
            .into_iter()
            .filter(|r| r.path.starts_with("/outbox/"))
            .collect();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].path, "/outbox/2026-09-30-a.md");
        assert_eq!(posts[0].body.as_slice(), corrected);
        assert_eq!(fs::read(&rejected_note).unwrap().as_slice(), bad);
        assert!(reason_file.is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fault_on_a_fresh_regular_file_gives_the_rule_at_once() {
        let dir = temp_dir("outbox-fault-fresh");
        let name = "2026-09-30-a.md";
        let path = dir.join(name);
        fs::write(&path, b"---\ndomain: billing\n---\n").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now()).unwrap();

        assert_eq!(fault(name, &path), Fault::Broken(Rule::Kind));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edit_during_the_upload_stays_in_the_outbox() {
        let dir = temp_dir("outbox-edit-201");
        let config = Config::for_test(&dir, "https://example.invalid");
        let name = "2026-09-30-a.md";
        let path = write_note(&config, name, NOTE.as_bytes(), old());
        let Checked::Ready(ready) = check(name, &path, SystemTime::now()) else {
            panic!("note must be ready");
        };
        let edited = b"---\nkind: fact\ndomain: billing\n---\n\n# Edited\n";
        fs::write(&path, edited).unwrap();

        let mut pushed = Pushed::default();
        let lines = std::cell::RefCell::new(Vec::new());
        let answer = remote::Answer {
            status: 201,
            body: stored("2026-10-01T00:30:00+02:00"),
        };
        let month = received_month(&answer.body);
        apply_answer(&config, *ready, &answer, month, &mut pushed, &|line| {
            lines.borrow_mut().push(line.to_string());
        });

        assert_eq!(fs::read(&path).unwrap().as_slice(), edited);
        assert!(!config.sent_dir().exists());
        assert_eq!(pushed.sent, Vec::<PathBuf>::new());
        assert_eq!(pushed.settling, 1);
        assert!(pushed.stopped.is_none());
        assert_eq!(
            lines.borrow().as_slice(),
            [
                "The note 2026-09-30-a.md changed while it was sent, so the new text waits for \
                 the next run."
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edit_during_the_upload_is_not_rejected() {
        let dir = temp_dir("outbox-edit-400");
        let config = Config::for_test(&dir, "https://example.invalid");
        let name = "2026-09-30-a.md";
        let path = write_note(&config, name, NOTE.as_bytes(), old());
        let Checked::Ready(ready) = check(name, &path, SystemTime::now()) else {
            panic!("note must be ready");
        };
        let edited = b"---\nkind: fact\ndomain: billing\n---\n\n# Edited\n";
        fs::write(&path, edited).unwrap();

        let mut pushed = Pushed::default();
        let answer = remote::Answer {
            status: 400,
            body: r#"{"error":"bad note"}"#.to_string(),
        };
        let month = received_month(&answer.body);
        apply_answer(&config, *ready, &answer, month, &mut pushed, &quiet);

        assert_eq!(fs::read(&path).unwrap().as_slice(), edited);
        assert!(!config.rejected_dir().exists());
        assert_eq!(pushed.rejected, Vec::<Rejected>::new());
        assert_eq!(pushed.settling, 1);
        assert!(pushed.stopped.is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_note_that_went_away_during_the_upload_does_not_stop_the_run() {
        let dir = temp_dir("outbox-gone-upload");
        let config = Config::for_test(&dir, "https://example.invalid");
        let name = "2026-09-30-a.md";
        let path = write_note(&config, name, NOTE.as_bytes(), old());
        let Checked::Ready(ready) = check(name, &path, SystemTime::now()) else {
            panic!("note must be ready");
        };
        fs::remove_file(&path).unwrap();

        let mut pushed = Pushed::default();
        let answer = remote::Answer {
            status: 201,
            body: stored("2026-10-01T00:30:00+02:00"),
        };
        let month = received_month(&answer.body);
        apply_answer(&config, *ready, &answer, month, &mut pushed, &quiet);

        assert!(!config.sent_dir().exists());
        assert_eq!(pushed.sent, Vec::<PathBuf>::new());
        assert_eq!(pushed.settling, 0);
        assert!(pushed.stopped.is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_moved_does_not_hold_back_the_others() {
        let server = server_with(
            write_token(),
            vec![
                Route::post(
                    "/outbox/2026-09-30-good.md",
                    stored("2026-10-01T00:30:00+02:00"),
                )
                .status(201),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-blocked-reject");
        fs::create_dir_all(config.outbox_dir()).unwrap();
        // A regular file at outbox/rejected stops any move into rejected/.
        fs::write(config.rejected_dir(), b"blocker").unwrap();
        write_note(&config, "2026-09-30-bad.md", b"no frontmatter", old());
        write_note(&config, "2026-09-30-good.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(
            pushed.sent,
            vec![config.sent_dir().join("2026-10").join("2026-09-30-good.md")]
        );
        assert!(pushed.sent[0].is_file());
        assert_eq!(pushed.rejected, Vec::<Rejected>::new());
        let stopped = pushed.stopped.expect("the file error is reported");
        assert!(stopped.contains("2026-09-30-bad.md"), "got {stopped}");
        assert_eq!(pushed.failure, Some(Failure::new(Cause::Other)));
        let state = read_push_state(&config).expect("push.json is written");
        assert_eq!(state.last_push_notes, 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rejected_note_with_a_very_long_name_counts_as_rejected() {
        let server = server_with(
            write_token(),
            vec![
                Route::post(
                    "/outbox/2026-09-30-good.md",
                    stored("2026-10-01T00:30:00+02:00"),
                )
                .status(201),
            ],
        );
        let (dir, config) = config_for(&server, "outbox-long-name");
        let long_name = format!("2026-09-30-{}.md", "a".repeat(236));
        assert_eq!(long_name.len(), 250);
        write_note(&config, &long_name, NOTE.as_bytes(), old());
        write_note(&config, "2026-09-30-good.md", NOTE.as_bytes(), old());

        let pushed = push(&config, &quiet).unwrap();

        assert_eq!(pushed.rejected.len(), 1);
        assert_eq!(pushed.rejected[0].name, long_name);
        assert_eq!(pushed.rejected[0].rule, Rule::Name);
        assert!(config.rejected_dir().join(&long_name).is_file());
        assert_eq!(
            pushed.sent,
            vec![config.sent_dir().join("2026-10").join("2026-09-30-good.md")]
        );
        assert!(pushed.sent[0].is_file());
        let stopped = pushed.stopped.expect("reason-file error is reported");
        assert!(stopped.contains(&long_name), "got {stopped}");
        assert_eq!(pushed.failure, Some(Failure::new(Cause::Other)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_changes_during_the_read_waits() {
        let dir = temp_dir("outbox-read-changed");
        let path = dir.join("2026-09-30-a.md");
        fs::write(&path, NOTE.as_bytes()).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - old()).unwrap();
        let before = fs::symlink_metadata(&path).unwrap();

        // Different length and time on the same file.
        fs::write(&path, format!("{NOTE}extra\n")).unwrap();
        assert!(matches!(read_capped(&path, &before), Ok(Capped::Changed)));

        // Different time with the same length on the same file.
        let before_time = fs::symlink_metadata(&path).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - old()).unwrap();
        assert!(matches!(
            read_capped(&path, &before_time),
            Ok(Capped::Changed)
        ));

        fs::remove_dir_all(&dir).unwrap();
    }
}
