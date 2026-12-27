# Changelog

All notable changes to `brainmaker` are recorded here.

## 0.1.13 (2026-12-27)

- `status --json` prints the state of the machine as one JSON document on one line, with `"schema": 1` and fields that keep their names, so a script can ask whether brainmaker is current with `brainmaker status --json | jq -r .content.state`. The document names no address, no credential length, and no operator; `--endpoints` adds the two URLs and the reasons of a failed check. The rows of `status` without `--json` stay the same.
- `push` now refuses a note whose frontmatter holds a line break other than LF or CRLF, such as a lone carriage return or a Unicode line separator, and moves it to `rejected/` with the rule and line. Before, the server stored it and `admin pull-outbox` refused it on every run, where it stayed at the head of the list for good.
- `admin pull-outbox` now collects the notes behind one it cannot write: it asks for larger pages, up to 200 notes, when notes fail and still wait, retries a full failing page once with the larger page, and asks again with half as many notes when a page is past the 8 MiB cap. It keeps the smaller size for the run, logs when 200 or more failed notes, or a full page of the smaller size with only failed notes, hide the notes behind them, and names a body past its limit as too large instead of unreachable.
- A removal that the administrator ordered now goes past a file in `~/.claude` that brainmaker cannot change, such as a `CLAUDE.md` with a damaged block or a `settings.json` that is not JSON: it leaves that file as it is, removes everything else, reports `removed`, and `sync` prints which file stayed, even under `--quiet`. Before, such a file stopped the removal, and the content and the sealed credentials stayed on the machine. `uninstall` and `unlink` still stop at such a file.
- `sync` now cuts `agent.log` in place at its start when it is over 1 MiB, keeping at most the last 256 KiB from the start of a line; a missing log, a symbolic link, or an error leaves the file as it is, and the cut prints nothing and changes no exit code.
- `push` and the push step of `sync` now move a note to `sent/` only when the server's answer carries the `received_at` that proves it holds the note. Before, any answer with HTTP 200 or 201 counted, so the maintenance page of a proxy, direct or behind a redirect, filed every waiting note under `sent/unknown/` while the server held none of them. Without `received_at` the note now stays in `outbox/`, and the run stops and says why. A note, a report, or an admin request that carries a body no longer follows a redirect.
- GitHub now retries failed release jobs up to five times when a job never got a runner and no job failed or timed out.
- The import of a provisioning file now flushes the sealed store to the disk, opens it again, and compares the settings before it deletes the file. When the store does not read back, the run fails and the file stays. A value that is itself in quotes no longer loses them after the first run, and a provisioning file at the path of the store is refused. `link` and `self-update` also flush `settings.json`, `CLAUDE.md`, and the program copy before they replace them.
- The GitHub release workflow now refuses a release whose tag moved or disappeared during the run, a build that cannot open the settings that the last release sealed, and a manifest that lacks one of the five platforms. The repository variable `BRAINMAKER_CONFIG_KEY_CHANGED_IN` names the one version that may change the configuration key.
- The documents now give the order of a key rotation: the release that adds a new key is still signed with the old key, because installed clients hold only the old one. The guide now starts with the published program and warns that a build from source seals the settings with the public development key, which no published build can open. The manual now names the two failures that exit 1 after the new content or the new program is in place.
- A failed write to standard output or standard error no longer aborts a run: a line that cannot be written is dropped while the command still does its work, a JSON document, the version, the help, or the session context that cannot be written exits 1, a closed pipe is no error, and an argument that is not valid Unicode exits 1 with an error instead of panicking.
- `admin diagnose` now names a client that stopped syncing, says when a silent client has no report that the server deletes reports after 30 days by default, says when it could not read a machine's Claude settings, and tells the administrator to update a client whose build refused the removal order's key or run `brainmaker uninstall` when that is not possible.
- `admin retire` now names each client older than 0.1.10 after it stores the orders, and no longer says every client removes brainmaker at its next sync when every client is too old.
- `admin status` now marks retired unregistered clients and all-retired operators, adds `retired` to each unregistered client in its JSON, and its manual explains that `waiting` and `outbox_pending` were counted before the last sync sent its notes.
- `sync` now reports a response body past its limit as larger than the limit and records the cause as `other`, instead of a failed read with cause `unreachable`.

## 0.1.12 (2026-12-22)

- `admin diagnose` now varies its failed-removal finding by platform: on macOS it tells the administrator that the hourly agent tries again while the program copy is there and not to revoke the client before it reports the removal; on other platforms it says nothing runs `sync` again once the hook is gone and someone must run `brainmaker sync` or `brainmaker uninstall`; with no platform it names both cases.
- `admin diagnose` now always asks the server for up to 1000 run log lines when computing findings and applies `--limit` only to the lines it prints or writes as JSON, so rejected-note rules and other log findings do not disappear past the default 20-line output window.
- `admin diagnose` now names the server or the issuer for HTTP 403, 404, 429, and other HTTP push failures, because failed token requests log `http` too, and explains `other` failures instead of saying the run log names no cause.
- `admin retire` now prints whether each client that already holds a removal order keeps or removes its outbox, and exits 1 with an error when `--remove-outbox` is given and an existing order keeps the outbox (after storing orders for any other selected clients).
- The GitHub release workflow now reads only the `PUBLIC_KEYS` block of `src/signature.rs` when checking that a software signing key is compiled in, instead of searching the whole file where a content or removal key could make the check pass.
- The documentation (`docs/flow.md`, `docs/server-api.md`, and `docs/security.md`) now matches `sync`'s behavior when a content release fails its signature or format check: with content already installed and without `--force`, the release is never installed, `sync` prints two `notice:` lines to standard error, records the cause in the run log, keeps the installed content, and exits 0; with nothing installed or with `--force`, it exits 1.
- `push` now checks that a note is still the same unchanged regular file before moving it to `sent/` or `rejected/`, leaves a note that changes while it is read or sent in `outbox/` for the next run, and records a file move error on one note without stopping the other notes.
- `admin pull-outbox` now flushes the target directory on Unix before acknowledging a page of notes, so a power loss after acknowledgement does not lose a note the server no longer offers. It also ends the run with an error when the server offers a page holding only notes already acknowledged in the same run, instead of looping, and logs a notice when the 1000-note limit ends a run.
- At the start of a session, `session-context` now waits up to 10 seconds for a running `sync`, so a new briefing, operator name, or rejected note reaches Claude in that session and not in the next one. Claude Code starts both commands together, and `session-context` used to read the files while `sync` still changed them. With no `sync` running, the command takes 500 ms longer. `uninstall` also removes the new lock file, `.session.lock`.
- `admin pull-outbox` now always writes `author` and `review_flags` right after the opening `---` of a note, and drops every other line of the two keys. Before, a key that was present was replaced where it stood, so a note with an open quote above it could hide both keys, and the review flags with them, from a YAML reader. A note whose frontmatter holds a line break other than LF or CRLF, such as a lone carriage return, now stays on the server, because it could override the flags.
- On a machine with the `SessionStart` hook, `sync` now links each new skill of a content release and removes the link of each dropped skill under `~/.claude/skills`, so a new skill reaches Claude without running `link` again. `link` removes a stale skill link too. `--quiet` hides the lines that report each link.
- An empty `BRAINMAKER_CONFIG` environment variable now counts as absent, matching every other configuration variable, instead of failing as a path that is not a file.
- `rust-toolchain.toml` now pins Rust 1.100.1, and `Cargo.toml` declares `rust-version = "1.100"`. The Forgejo CI installs and checks the same release.
- The repository follows arch 0.3.0, whose managed `clippy.toml` sets `msrv = "1.100"`.
- Test assertions and two notices now use the forms that clippy 1.100 asks for. No command, option, output, or exit code changed.
- A failed or stopped swap no longer costs a machine its program or its content. On Linux and macOS, `self-update` replaces the program with one rename, so a killed run leaves the old program or the new one. On every system, `self-update` keeps the previous program while no program is in place, and `sync` keeps the previous content in `.trash/` until `content/` exists again.
- A `self-update` that finds itself current now also replaces an older or damaged copy at `<root>/bin/brainmaker`, which the `SessionStart` hook runs. Before, a copy that one update failed to replace stayed on the old version until the next release. The run replaces the copy only when the running program is the published build, and never replaces a newer copy.

## 0.1.11 (2026-12-20)

- At the start of a session, `session-context` now tells Claude about rejected notes in the outbox: tell the operator first, then correct each note. It names at most five, each with the rule it breaks, and also says how to write a valid note.
- The import of a provisioning file now warns about each line whose key this version does not know. The warning names the file and the line number alone, because such a line can be the rest of a client secret that wrapped.
- The session context now stays within 10,000 bytes. Claude Code shows the model only a short preview of a longer one, which lost the briefing and the outbox section. The outbox section now comes before the content files, and a file that does not fit is cut at a line end and says where to read on.
- Some error messages and some debug output could show a secret. They no longer do. An error about the provisioning file now names the line number or the key, and prints no text of the file; the errors for a base URL and a route print no value either.
- `sync` now refuses an archive entry that is larger than its declared size, and skips an entry that carries a drive letter inside its path.
- `sync` and `self-update` now release the run lock as soon as they finish, so a child process that still holds a copy of the file does not keep the lock.
- Raised `serde` to 1.0.230, `serde_json` to 1.0.157, `ureq` to 3.5.2, and `zip` to 9.10.0, and replaced `anyhow` with `thiserror` 2.0.21.
- Every dependency requirement is pinned to an exact version, with default features off and only the used features named, and `rust-toolchain.toml` pins Rust 1.96.1. `tools/check` is the one gate: it checks the shell scripts, formatting, clippy with `-D warnings`, the arch rules, and the tests.
- GitHub now holds only the release workflow, which tests the code on all three systems, builds the release, and signs and publishes it only for a tag. The release notes come from this file, through `tools/release-notes`.
- The documentation is new in structure: a guide for operators and administrators, a release guide, the manual pages `brainmaker(1)`, `brainmaker-sign(1)`, and `brainmaker.env(5)`, and one numbered record for each design decision. `docs/INDEX.md` lists every document.

## 0.1.10 (2026-10-07)

- Added `brainmaker admin retire <OPERATOR>` and `brainmaker admin retire --client <CLIENT-ID>`. It asks first, signs a removal order for each selected client with the removal key, and stores the order on the server; `--remove-outbox` takes the outbox and every note in it, `--key <PATH>` names another removal key, and `--yes` skips the question.
- `sync` reads a removal order from the 410 answer to the content check and obeys it only when a key in `REMOVAL_KEYS` signed it and the payload names this client. It removes what `uninstall` removes, without a question, and prints what it did even with `--quiet`. The order says whether the outbox stays.
- After a removal, `sync` sends a removal report under the diagnostics route and removes the hourly LaunchAgent last. A failed check keeps the content and records the cause in the run log.
- `status` prints the removal key count on its signing line and says when a removal order waits. `admin diagnose` shows where a retired client's removal stands.
- This release adds the first removal key to `REMOVAL_KEYS`; a build with no key in that list obeys no order. `brainmaker-sign keygen` now names all three key lists.

## 0.1.9 (2026-10-06)

- `sync`, `push`, `self-update`, `link`, and `unlink` now write one line per action to `~/.brainmaker/diagnostics.jsonl`. After the outbox steps, `sync` sends the state of the machine and the new lines to the server, at most once in 30 minutes, with the sync token of the run.
- Each report holds at most 200 lines and 64 KiB, and the run log keeps at most 256 KiB. Every value is a word from a fixed list, a bounded number, a content hash, or a version; the report never holds a credential, a path, or the name or text of a note.
- Added `brainmaker admin diagnose <OPERATOR>` and `admin diagnose --client <CLIENT-ID>`, with `--limit` and `--json`. It prints what the server saw, the last reported state, and the newest run log lines, and names why no note arrives.
- `admin diagnose` now counts entries in the outbox that `push` ignores (`outbox.ignored`) and reports them in a finding. Its absent-hook and never-wrote findings end with what to check for an operator in Cowork.
- `status` adds a `reported` row with the age of the last report, and `uninstall` removes the run log, the report record, and the report lock.

## 0.1.8 (2026-09-30)

- Added `brainmaker push`, which sends the notes in `~/.brainmaker/outbox/` now, and `sync` now sends them at the end of each run. A note is sent after it has been unchanged for 60 seconds, then moves to `outbox/sent/<YYYY-MM>/`; a note that breaks a rule or is refused with HTTP 400 or 413 moves to `outbox/rejected/`, beside a `<name>.reason.txt` file.
- `sync` asks the server for the operator name after the content step and writes it to `~/.brainmaker/operator`. It also sends the platform, the installed content, and the count of waiting notes as headers on `content/latest`.
- `status` adds `operator`, `outbox`, and `pushed` rows, and `session-context` adds an outbox section from local files only. `push` exits 1 when a note stays in the outbox because the server or the issuer did not take it.
- Added the admin commands `brainmaker admin pull-outbox <DIR>`, `admin status`, and `admin syncs <OPERATOR>` or `admin syncs --client <CLIENT-ID>`; `admin status` and `admin syncs` take `--json`, and `admin syncs` takes `--limit`. `pull-outbox` writes each waiting note into `DIR`, sets `author` and `review_flags` from the server, and never replaces a file; every admin command asks for a token with the scope `outbox:read`.
- `link` asks the issuer which outbox scopes the credential holds before it writes anything. For a credential that can read the outbox and cannot send notes, it copies the program and writes an agent that runs `self-update` alone, writes nothing into `~/.claude`, and removes any skill link, hook entry, or block that an earlier run wrote. When the issuer gives no clear answer, `link` stops with nothing changed.
- A note that disappears between the listing and the upload no longer stops `push`; it is treated as gone, and the other notes continue. `admin pull-outbox` removes temporary files left by a stopped run.

## 0.1.7 (2026-09-29)

- `sync` now holds a lock from download to the end of the install and waits up to 30 seconds for another run. If the lock is still held, it keeps the installed content, prints a notice, and exits 0; `self-update` holds its own lock and fails after 30 seconds. A run killed between the two renames of a swap now restores the stranded content.
- A content release now carries a `sequence`. Once a sequence is installed, `sync` refuses a signed release with another hash and a lower, equal, or missing sequence; `--force` installs it anyway. `brainmaker-sign sign-content` takes an optional `SEQUENCE` argument, which defaults to the time of signing.
- The CLI refuses a flag as a value, a repeated value flag, and a flag that has no effect with the chosen command. For example, `uninstall --dir --yes` no longer sets the root to a directory named `--yes`.
- `link` writes `settings.json` and `CLAUDE.md` through a temporary file and a rename, keeps the key order and file mode, refuses a damaged marker pair, and quotes hook paths by the shell's rules. On Windows, `link`, `unlink`, and `uninstall` now remove skill links correctly.
- `self-update` compares the whole `--version` line of the staged binary, removes temporary files left by a stopped update, and checks the download SHA-256 with the shared helper. A download past its limit names the limit and leaves no file.
- Import checks routes and credentials before it writes the sealed store, so a bad provisioning file leaves the previous store and the file in place. A token lifetime from the server is capped at one hour, and `status` adds a `binding` line with a warning at import when the binding is weak. `brainmaker-sign keygen` creates the key owner-readable only in one step and refuses a symbolic link.

## 0.1.6 (2026-09-28)

- On macOS, `brainmaker link` now installs a LaunchAgent that runs `self-update` and then `sync` through `/bin/sh` at minute 0 of every hour and at each login. The two commands are joined with `;`, so a failed update does not stop the content sync.
- The agent writes its output to `<root>/agent.log`, one date line per run and any errors. An unchanged agent file is left alone, and a `launchctl` failure is reported as a notice.
- Added `--agent-dir <PATH>`: with `link`, `unlink`, and `uninstall`, it writes the LaunchAgent to `PATH` and never loads it. When `--claude-dir` is given without `--agent-dir`, no LaunchAgent is written.
- `unlink` and `uninstall` unload and remove the LaunchAgent, and `uninstall` names it in the question and removes `agent.log` with the root.

## 0.1.5 (2026-09-28)

- Added `brainmaker uninstall`: it removes what `link` wrote into `~/.claude`, then the content, the sealed settings, the state file, and the program copy under the root, and then the root itself when it is empty.
- It asks first; `-y` or `--yes` removes without asking. Without a terminal, it refuses unless `--yes` is given. It loads no settings and rejects `--config`, `--keep-config`, and `--url`.
- It changes nothing when the root exists but holds neither `state.json` nor the sealed store, and it leaves any file it did not write. A root reached through a symbolic link loses only the link.
- `--claude-dir <PATH>` now applies to `uninstall` too.

## 0.1.4 (2026-09-21)

- Updated `ureq` from 3.4.0 to 3.4.2, the HTTP client that talks to the API.
- Updated `dirs` from 6.0.0 to 7.0.0, which locates the home directory.
- No command, option, or output changed in this release.

## 0.1.3 (2026-09-07)

- `sync` keeps the installed content and exits 0 when the server cannot be reached; it fails only when nothing is installed or `--force` is given. `status` prints `<unknown>` for the latest hash and the reason it cannot check.
- `link` copies the binary under `<root>/bin` and the `SessionStart` hook runs that copy by its full path with `--dir`, so the hook survives deleting the download archive and a home directory with a space. `self-update` replaces the copy too.
- A relative `--dir` is made absolute before anything is written, so links and the hook survive a `cd`.
- The first run searches the working directory for `brainmaker.env` only when no sealed store exists, so a project file cannot replace stored settings when the hook runs there.
- Fix: `link` no longer deletes the installed binary when the root is reached through a symbolic link. The copy is staged beside the target and renamed, which avoids `ETXTBSY` while the binary runs.
- `status` prints both trusted key counts on one `signing` line, software keys and content keys.

## 0.1.2 (2026-09-07)

- Added `brainmaker link`, `brainmaker unlink`, and `brainmaker session-context`. `link` symlinks each shipped skill that has a `SKILL.md` into `~/.claude/skills`, adds a `SessionStart` hook that runs `sync` then `session-context`, and adds a marked block to `~/.claude/CLAUDE.md`. `unlink` removes only what `link` wrote.
- `session-context` prints the hook's JSON from local files: `CLAUDE.md`, `wiki/hot.md`, `agent-memory/OPEN-THREADS.md`, and `agent-memory/PREFERENCES.md`. Each file has its own byte cap, 24 KiB for the briefing and 8 KiB for a working note, under a 64 KiB overall cap; a cut names the file and both sizes.
- `link` and `unlink` accept `--claude-dir <PATH>`. A skill name that already exists as a real directory is left alone with a notice.
- Content releases now verify against a content key list separate from the software key list. `brainmaker-sign sign-content <KEY-FILE|-> <ARCHIVE> <HASH> <ENVELOPE-FILE>` signs an archive, and `verify` accepts a content release.
- `sync` verifies the content release signature over the served bytes, takes the hash from the signed payload, refuses a release with a `url` field or a size of 0 or above 512 MiB, and checks the archive size and SHA-256 before extraction.

## 0.1.1 (2026-09-07)

- Failed HTTP responses now print the HTTP status and, when the server sent one, the server's own message after a colon, on one line and cut at 200 characters.
- A failed token request joins the server's `error` and `error_description` fields into one message.
- A response body that is not the expected JSON object is printed as it stands. A failed download checks the status before it creates the destination file.

## 0.1.0 (2026-09-05)

- First release: `brainmaker sync` keeps `~/.brainmaker/content` in step with the content API. It compares the content hash, downloads the archive when needed, extracts it into a staging directory, and swaps it into place, restoring the previous content if the swap fails.
- `brainmaker status` prints the installed and latest hashes and both software versions. `brainmaker self-update` replaces the binary after it checks the SHA-256 and the `--version` output; `--check` reports a newer version and installs nothing.
- The first run imports `brainmaker.env` next to the binary or the file named by `--config`, seals the settings under `~/.brainmaker/confidential/` bound to the machine, and removes the plain file unless `--keep-config` is given.
- The provisioning file uses `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`, `SWETSI_CLIENT_ID`, and `SWETSI_CLIENT_SECRET`, plus five optional route keys with defaults. A plain-HTTP base URL is refused unless its host is this machine.
- `sync` checks each archive entry for an escaping path, a symbolic link, permissions, and size. It caps one entry at 256 MiB and the whole archive at 1 GiB.
- `brainmaker-sign`, built with `--features sign`, generates keys and signs or verifies the software manifest. `self-update` installs only a manifest signed by a key compiled into the binary.
