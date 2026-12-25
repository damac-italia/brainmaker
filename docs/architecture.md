+++
title = "Architecture"
kind = "reference"
aliases = ["architecture", "modules", "boundaries", "data-model"]
verified = 2026-12-25
related = ["INDEX.md", "server-api.md", "flow.md", "security.md", "adr/INDEX.md", "man/brainmaker-sign.md"]
+++

# Architecture

`brainmaker` is one Rust binary. It has no plugin system and no local database. The same binary carries the admin commands, which the admin runs on an install like everyone else's. On macOS, `link` also installs an hourly `LaunchAgent` ([ADR-0011](adr/0011-hourly-macos-launchagent.md)); on other systems no scheduled agent runs. A command run loads settings, gets one access token for each scope that it needs, makes a bounded number of further HTTP requests, may write the filesystem, and exits; help and version print and exit without settings. A `sync` makes at most three requests for the content and the software, one for the operator name, one for each note that is ready in the outbox, and one for the diagnostic report, at most once in 30 minutes. `uninstall` is the exception: it loads no settings and opens no socket. A `sync` that receives a removal order stops after the content check, removes brainmaker from the machine, and makes at most one more request: the removal report.

A second binary, `brainmaker-sign`, builds only under the `sign` feature and never ships. [brainmaker-sign(1)](man/brainmaker-sign.md) documents its commands.

## Components

| Module | Role | Depends on |
|---|---|---|
| `main` | Entry point: picks the command, prints the help, the version, the session context, the final error line, and the lines of the `log` closure; the files below `src/commands/` print the rest | `cause`, `cli`, `commands`, `config`, `diagnostics`, `link`, `selfupdate` |
| `cli` | Argument parsing, the check that each option applies to the command, and the help text | none |
| `commands` | The command layer: runs each command, prints its result, holds the shared session lock over the content, skills, and outbox steps of `sync`, and joins the command errors for `main` | `admin`, `auth`, `cause`, `cli`, `config`, `diagnostics`, `link`, `lock`, `outbox`, `remote`, `removal`, `schedule`, `secretstore`, `selfupdate`, `signature`, `state`, `sync`, `uninstall`, `serde_json` |
| `config` | Settings load, the import check, the root and every path under it (`Layout`), route and URL building, credential checks, size limits, hash validation | `auth`, `files`, `provision`, `secretstore`, `url` |
| `auth` | The OAuth2 client-credentials exchange, the bound on the token lifetime, the access token cache with one token per scope, and the `invalid_scope` error | `config`, `provision`, `remote`, `ureq`, `serde_json` |
| `url` | URL origin parsing, and the rule that a base URL must use TLS except for a loopback host | none |
| `provision` | Provisioning file discovery, parsing, validation | `files`, `url` |
| `secretstore` | Seal and open the stored settings, report what binds them to the machine, restrict file modes | `files`, `ring` |
| `remote` | HTTP GET as text, streamed download to a file, the signed content release, the note upload, `whoami`, the admin API requests, the upload of the diagnostic report and of the removal report, the removal order that a `410` answer to the content check carries, and the removal of control and direction characters from server text | `auth`, `cause`, `config`, `digest`, `files`, `removal`, `signature`, `ureq`, `serde_json` |
| `outbox` | The note rules and the word for each one, the checks of the upload path, push, the moves to `sent/` and `rejected/`, the counts, the report headers, and the operator file | `auth`, `cause`, `config`, `files`, `lock`, `remote`, `selfupdate`, `state`, `serde_json` |
| `diagnostics` | The run log, the state of the machine and the places outside the root, the words and value rules that a report may hold, and the send with its interval and its record | `auth`, `cause`, `config`, `link`, `lock`, `outbox`, `remote`, `schedule`, `selfupdate`, `state`, `sync`, `ring`, `serde_json` |
| `cause` | The cause of a failure as one word from a fixed list, the HTTP status, the text of an error and its sources joined by colons, and the matches that read a cause from every error type that a step of the run log can end with | `auth`, `link`, `outbox`, `remote`, `removal`, `selfupdate`, `signature`, `sync` |
| `files` | The shared error of a step on the file system, and the helpers that name the step and the path | none |
| `admin` | The admin commands: `pull-outbox` with its frontmatter stamp and its no-replace write, the fleet view and the admin's shape of it, the merged sync log, `diagnose` with its findings and with the removal of a retired client, and `retire`, which signs a removal order for each client of an operator and stores it | `auth`, `cause`, `config`, `diagnostics`, `files`, `link`, `lock`, `outbox`, `remote`, `removal`, `selfupdate`, `version`, `ring`, `serde_json` |
| `sync` | The update flow: compare versions, download, extract, swap the content directory, write the state, and return a removal order in place of an install | `archive`, `cause`, `config`, `digest`, `files`, `lock`, `outbox`, `remote`, `removal`, `state` |
| `archive` | Zip extraction and its safety checks | `config`, `files`, `zip` |
| `state` | `state.json` read and atomic write | `files`, `serde_json` |
| `lock` | The file locks under the root: the exclusive locks that keep two runs from doing the same work at once for install, update, push, diagnostic report, and admin collection, and the shared lock that `sync` holds and `session-context` waits for | `files` |
| `selfupdate` | The software check and update: envelope and manifest parse, platform build choice, checksum, binary swap, and the replacement of the copy under the root | `config`, `digest`, `files`, `link`, `lock`, `remote`, `signature`, `version`, `serde_json` |
| `signature` | Ed25519 check of a manifest, a content release, or a removal order, and the three trusted key lists | `ring` |
| `digest` | SHA-256 over a file, and the checked form of a digest string | `files`, `ring` |
| `link` | Write and remove the bridge to `~/.claude`: the skill links and their refresh after a content step, the hook, the marked block, the session context, the wait for a running `sync` before the session context reads a file, the shell quoting of the hook command, the binary copy under the root, the outbox directory, the hourly macOS `LaunchAgent`, the role check that leaves the admin's Claude unconnected, and the read of which pieces of the bridge are there | `auth`, `config`, `files`, `lock`, `outbox`, `schedule`, `serde_json` |
| `schedule` | Write, load, unload, and remove the hourly macOS `LaunchAgent`, and remove it from a run that it started | `cause`, `files` |
| `version` | Version string comparison and validation | none |
| `uninstall` | Remove the bridge, what `brainmaker` wrote under the root, and then the root. The outbox stays, unless a removal order says that it goes. | `cause`, `config`, `files`, `link`, `outbox`, `schedule`, `secretstore`, `state` |
| `removal` | The removal order: the checks that decide whether this client obeys one, the removal itself through `uninstall`, the removal report, and the signer that `admin retire` signs an order with | `auth`, `cause`, `config`, `diagnostics`, `files`, `lock`, `remote`, `schedule`, `signature`, `sync`, `uninstall`, `ring`, `serde_json` |

| Submodule | Holds |
|---|---|
| `admin::diagnose` | Reads the diagnostics of each selected client from the server, checks the values that are not words of a fixed list, and returns each diagnosis with its findings. |
| `admin::diagnosis_lines` | Builds the lines that `admin diagnose` prints for one client. |
| `admin::findings` | Names each cause that the server and the client's report show for a client that sends no note, or that is not current. |
| `admin::fleet` | Reads the fleet view from the server and picks the clients that an operator or a selector names. |
| `admin::pull_outbox` | Collects the notes that wait on the server into a directory, stamps their frontmatter, checks each value that reaches the disk and the SHA-256 of the text, and acknowledges each note that reaches the disk without replacing a file. |
| `admin::removal_view` | Reads what the server holds about the removal of one client: the order that the admin stored and what the client said that it did. |
| `admin::retire` | Plans the retirement of clients, writes the text of the question, and signs and stores one removal order for each client that gets one. |
| `admin::rules` | Checks of the values that the admin commands read from the server: a time, a client ID, and an operator name. |
| `admin::status` | The fleet view in the shape of the admin's brief: the state of each team and the lines that the status command prints. |
| `admin::syncs` | Reads the sync log of one client or of an operator's clients, and builds one line for each sync. |
| `commands::admin` | The `admin` commands: the notes, the fleet state, the syncs, the diagnoses, and the removal orders. |
| `commands::output` | The one place that writes to standard output and standard error: a line that cannot be written is dropped, a document that cannot be written is an error, except on a closed pipe, and a question that cannot be written is always an error. |
| `commands::push` | The `push` command: sends the notes in the outbox to the server now. |
| `commands::self_update` | The `self-update` command: checks the software manifest and replaces this build. |
| `commands::status` | The `status` command: collects one snapshot of this machine, decides the state of the content, and prints the snapshot as lines or as a document. |
| `commands::status::document` | The JSON document of `status --json`: its fields, its words, and what only `--endpoints` adds. |
| `commands::sync` | The `sync` command: takes the shared lock on `.session.lock` over the content step, the skill step (`skills_step`), and the outbox steps, releases it before the diagnostic report and the software check, and handles removal orders. |
| `commands::uninstall` | The `uninstall` command: removes brainmaker from this machine. |
| `config::credentials` | What the client-credentials grant needs (`Credentials`), and the checks on each value (`CredentialError`). |
| `config::error` | The errors of the configuration (`ConfigError`, `ValueError`), and the invalid content hash (`InvalidHash`). |
| `config::layout` | The root, and every path under it (`Layout`, `LayoutError`). |
| `config::routes` | The ten routes of the two APIs, and the checks that a configured route passes (`Routes`, `RouteError`). |
| `config::urls` | The URL of each request: every one is a route under a base URL. |
| `diagnostics::event` | The words, the value rules, and the event that one line of the run log holds. |
| `diagnostics::report` | The diagnostic report: what it holds, when it goes, and how it is sent. |
| `diagnostics::run_log` | The run log: the lines that one command writes about what it did, the file that holds them, the cut that keeps the newest part, and the read that returns only valid events. |
| `diagnostics::state` | The state of this machine, read from its files alone, and the places outside the root where `link` writes. |
| `link::bridge` | What the bridge to the content directory currently looks like: the hook, the marked block, and the skill links. `hook_runs` says whether the hook is the one of a given root. |
| `link::briefing` | The marked block in the user's `CLAUDE.md`: writes and removes that block, and refuses a damaged one. |
| `link::context` | The session context that the hook prints at every session start: the header, the outbox section with the format of a note and the rejected notes, and the content files, which share the room left under one limit. Before it reads a file, `wait_for_sync` waits for a `sync` holding `.session.lock` to release it. |
| `link::files` | Reads and atomic writes of the files that this module manages: a write keeps the mode of the file and follows a symbolic link at its path. |
| `link::program` | The copy of this binary under the root, and the shell command that names it: the hook and the scheduled agent run that copy. |
| `link::settings` | The `SessionStart` hook in the user's `settings.json`: adds the hook, finds its entries, and removes it again. |
| `link::skills` | The symbolic links from the user's Claude configuration to the shipped skills: links them, removes them, and removes a link without touching its target. `prune_skills` removes a link into the content whose skill the content no longer ships, and leaves a real directory and a link to another target untouched. |
| `outbox::counts` | The counts and report headers: how many notes wait, how many were rejected, how many were sent, the rejected notes newest first, and what `content/latest` reports. |
| `outbox::note` | The note rules: the note name, the frontmatter, and the checks that a note body must pass before push sends it. |
| `outbox::operator` | The operator file: asks the server which operator this client belongs to, and reads the name back for Claude. |
| `outbox::push` | Push: sends the notes that the server accepts, refuses local ones, moves each file to `sent/` or `rejected/`, records the last push, and checks a rejected note again for the session context. |
| `remote::error` | The errors of the two APIs: a request that failed (`RequestError`), and an answer that this client cannot use (`RemoteError`). |

The `Depends on` column leaves out `serde` and `thiserror`, which nearly every module uses.

`testutil` is built for tests alone; it holds a loopback HTTP server, a signer whose key a test trusts, and a zip builder. The server records the headers and the body of each request, sends response headers, gives a route a list of replies, and answers the token route by the scope that the form asks for.

## Module graph

The graph is built from the module paths in `src/`, with the tests left out.

```mermaid
graph LR
    admin --> auth & cause & config & diagnostics & files & link & lock & outbox & remote & removal & selfupdate & version
    archive --> config & files
    auth --> config & provision & remote
    cause --> auth & link & outbox & remote & removal & selfupdate & signature & sync
    commands --> admin & auth & cause & cli & config & diagnostics & link & lock & outbox & remote & removal & schedule & secretstore & selfupdate & signature & state & sync & uninstall
    config --> auth & files & provision & secretstore & url
    diagnostics --> auth & cause & config & link & lock & outbox & remote & schedule & selfupdate & state & sync
    digest --> files
    link --> auth & config & files & lock & outbox & schedule
    lock --> files
    main --> cause & cli & commands & config & diagnostics & link & selfupdate
    outbox --> auth & cause & config & files & lock & remote & selfupdate & state
    provision --> files & url
    remote --> auth & cause & config & digest & files & removal & signature
    removal --> auth & cause & config & diagnostics & files & lock & remote & schedule & signature & sync & uninstall
    schedule --> cause & files
    secretstore --> files
    selfupdate --> config & digest & files & link & lock & remote & signature & version
    state --> files
    sync --> archive & cause & config & digest & files & lock & outbox & remote & removal & state
    uninstall --> cause & config & files & link & outbox & schedule & secretstore & state
```

The graph has cycles, such as between `auth` and `remote`, because every module belongs to one crate, so a module may name a module that names it.

## Boundaries

These boundaries separate the trusted code from data it does not control.

| Boundary | Crossed by | Enforced in |
|---|---|---|
| Network to disk | The content hash, the zip archive, the software manifest, the replacement binary | `signature::verify_content`, `config::validate_hash`, `archive::extract`, `digest::check_matches`, `signature::verify`, `version::validate`, `selfupdate::Build::checksum` |
| Network to disk | The operator name, and the month and the reason in the answer to a note | `outbox::update_operator`, which writes only a name that matches the operator rule; `outbox::push::received_month`, which gives no month for any other shape, so that the note stays in the outbox; `remote::printable` |
| Disk to network | The notes in the outbox | `outbox::push::check` and `outbox::push::read_capped`: a regular file and no symbolic link, the name rule, the 64 KiB cap, UTF-8, the frontmatter rules, and 60 seconds with no change |
| Network to disk | The notes that `admin pull-outbox` writes | `admin::pull_outbox::place`, which checks every value that reaches the file name or the frontmatter again, and the size and SHA-256 of the text; `admin::pull_outbox::stamp`; `admin::pull_outbox::write_new`, which never replaces a file |
| Disk to network | The run log and the state of the machine, in the diagnostic report | `diagnostics::run_log::read_log`: a regular file and no symbolic link, each line parsed into an `Event` whose words come from fixed lists, and `diagnostics::event::Event::is_valid` on every value. `diagnostics::state::state` builds the state from typed values. No byte of a file goes into the report as it stands. |
| Network to the terminal | The diagnostics that `admin diagnose` prints | A typed parse that refuses a field or a word it does not know, and `admin::diagnose::check_diagnostics` on the client ID, each time, each version, and each content hash |
| Network to disk | The removal order, which makes the client remove brainmaker from its machine | `removal::read`: `signature::verify_removal` over the served bytes, against `signature::REMOVAL_KEYS`; a typed parse that refuses a field it does not know; the one order word; and the signed client ID against the identifier of this client |
| Network to the terminal | The removal that `admin diagnose` prints | A typed parse that refuses a field or a word it does not know, and `admin::removal_view::removal_of` on the client ID and on each time |
| Network to a header | The access token | `auth::check_token`, which refuses a token that is empty, longer than 8192 bytes, or holds a character outside printable ASCII |
| Provisioning file to store | The endpoints and the client credentials | `provision::parse`, `provision::Settings::validate`, `provision::check_credential_set`, `url::check_base_url`, `config::Credentials::new` |
| Store to process | The sealed settings | `secretstore::open`, which authenticates the file before it returns bytes |

Only `remote` and `auth` open a socket, and both build the agent through `remote::build_agent`, so one place sets the timeouts and the user agent. Two places hold key material: `secretstore` holds the key that seals the settings, and `removal::Signer` holds the admin's removal key, which it reads from a file and never writes. Only `url` reads the scheme, host, and port of a URL, so both base-URL checks cannot drift apart. Only `src/commands/output.rs` writes to standard output and standard error; `src/main.rs` and the files below `src/commands/` call it, and every other module of `brainmaker` returns a typed error or reports through the `log` closure.

## Errors

Most modules define their own error type with `thiserror`; `diagnostics`, `lock`, `version`, `cause`, and `main` have none of their own. Most are enums. `auth::AuthError` is a struct that holds a URL and a `TokenError` reason, `signature::SignatureError` a document name and a `Reason`, `removal::OrderError` an `OrderReason`, and `config::InvalidHash` is a struct too. `files::FileError` is the shared error of a step on the file system: it names the step and the path, and a module wraps it in a variant of its own. A module wraps the error of another in a variant in the same way, and `commands::CommandError` joins the errors of the commands for `main`.

`cause::of` reads the cause and the HTTP status for the run log from the error type, in matches with no wildcard, so a new variant does not compile until somebody decides its cause. `cause::chain` writes the text that a person reads: the error and each source joined by colons.

No error type can be serialized, so the report takes a `cause::Failure`, which holds a cause word and an optional HTTP status, and no error text.

## Data model

### On-disk layout

```text
~/.brainmaker/
├── agent.log           the LaunchAgent's output: a date line per run, and errors; cut to its last 256 KiB past 1 MiB
├── bin/
│   └── brainmaker      0755, the copy that link writes and the hook and the agent run
├── confidential/       0700
│   └── config.enc      0600, the sealed endpoints, routes, and credentials
├── content/            the extracted content
├── diagnostics.json    {"last_attempt_at_unix": ..., "last_report_at_unix": ..., "sent_through": ...}
├── diagnostics.jsonl   the run log: one line for each thing that a run did
├── operator            the operator name that whoami gave, and one line feed
├── outbox/             0700, where Claude writes the end-of-session notes
│   ├── rejected/       each note that broke a rule, beside <name>.reason.txt
│   └── sent/<YYYY-MM>/ each note that the server holds, by the month it received it
├── push.json           {"last_push_at_unix": ..., "last_push_notes": ...}
├── .admin.lock         the lock that an admin command holds
├── .diagnostics.lock   the lock that sync holds while it sends the diagnostic report
├── .lock               the install lock that sync holds
├── .outbox.lock        the push lock that sync and push hold
├── .session.lock       the shared lock that sync holds and session-context waits for
├── .update.lock        the update lock that self-update holds
└── state.json          {"hash": "...", "updated_at_unix": ..., "sequence": ...}
```

`bin/brainmaker` appears only after `link` has run. `unlink` leaves it in place, because removing the file a running hook names would break a session that is already open. `uninstall` removes it, together with the rest of this tree that `brainmaker` wrote, except the outbox unless a removal order says that it goes.

`brainmaker` also creates `.staging/`, `.trash/`, and `.download.zip` under the root while it works, and removes all three before it exits, on success and on failure alike. The one exception is `.trash/` while `content/` is missing: it then holds the only copy of the content, and the next `sync` puts it back. `content/` is replaced on every update, so keep your own files elsewhere. `sync` takes a shared lock on `.session.lock` before the content step. It tries once, never waits, and ignores an error, and several `sync` runs can share the lock. It holds it over the content step, the skills step, and the outbox steps, and releases it before the diagnostic report and the software check, or before it obeys a removal order ([ADR-0021](adr/0021-session-context-waits-for-sync.md)). `session-context` waits for this lock: it looks up to 500 ms for a `sync` that holds it, then goes on as soon as none does, at most 10 seconds in total. `sync` also holds an exclusive lock on `.lock` while it installs, and `self-update` holds one on `.update.lock` while it replaces the program. The six lock files stay in the root between runs, and `uninstall` removes them.

`operator` and `push.json` are written through a temporary file, `operator.tmp` and `push.json.tmp`, and a rename. `push` writes `push.json` and the reason file beside each rejected note, moves the notes, and writes no other file: it never writes `state.json`, whose only writer is `sync` under `.lock`.

`diagnostics.json` is written the same way, through `diagnostics.json.tmp`. `diagnostics.jsonl` grows by one append for each run that leaves a line, and a cut writes the newest part through `diagnostics.jsonl.tmp` and a rename.

`self-update` writes `.brainmaker-probe-<pid>` and `.brainmaker-update-<pid>` beside the binary, and removes them before it exits. On Windows the second one carries the `.exe` suffix. Only Windows also writes `.brainmaker-old.exe`, the previous program. It stays until the next update, because Windows refuses to delete a running program. A run that is killed cannot remove its files, so the next `self-update` removes every `.brainmaker-probe-*` and `.brainmaker-update-*` file in that directory once it holds the update lock. That cleanup leaves every other file in that directory as it is.

### `state.json`

| Field | Type | Meaning |
|---|---|---|
| `hash` | string | Hash of the archive that produced the current `content/` |
| `updated_at_unix` | integer | Seconds since the Unix epoch at the last successful install |
| `sequence` | integer | The sequence of the installed release. The file leaves this field out when the release carried none. A reinstall of the installed hash keeps the higher value. |

A missing or corrupt file reads as `None`, which the caller treats as "not installed". That is not an error: the reinstall repairs the state.

### `push.json`

| Field | Type | Meaning |
|---|---|---|
| `last_push_at_unix` | integer | Seconds since the Unix epoch at the end of the last push that sent a note |
| `last_push_notes` | integer | How many notes that push sent |

A missing or corrupt file reads as no push. `status` prints the age of the push on its `pushed` line.

### `diagnostics.jsonl`

The run log. Each line is one JSON object: one thing that one run of `sync`, `push`, `self-update`, `link`, or `unlink` did.

| Field | Type | Meaning |
|---|---|---|
| `id` | string | 16 hexadecimal characters, drawn at random. The server stores a line once. |
| `at_unix` | integer | Seconds since the Unix epoch when the line was written |
| `command` | word | The command that ran |
| `code` | word | What it did, such as `content.updated` or `push.rejected` |
| `cause`, `rule` | word | Left out unless the line names the cause of a failure, or the rule that a note broke |
| `status`, `count` | integer | Left out unless the line names an HTTP status, or a number of notes |
| `hash`, `version` | string | Left out unless the line names a content hash, or a version of the program |

[Server HTTP API](server-api.md#diagnostic-report) lists every word. The file stays no larger than 256 KiB: a run that takes it past that size cuts it to at most its newest 128 KiB, starting at a line break. A line that is not of this shape is never sent.

### `diagnostics.json`

| Field | Type | Meaning |
|---|---|---|
| `last_attempt_at_unix` | integer | Seconds since the Unix epoch at the last try to send a report. A `link` or an `unlink` that worked moves it back, so that the next report is due at most 90 seconds later. |
| `last_report_at_unix` | integer | The same for the last report that the server stored. The file leaves it out until one is stored. |
| `sent_through` | string | The `id` of the newest line of the run log that the server holds |

A missing or corrupt file reads as no report, so the next `sync` sends one. `status` prints the age of the last stored report on its `reported` line.

### `config.enc`

| Offset | Bytes | Content |
|---|---|---|
| 0 | 5 | The magic `BMKR1`, which also serves as the AEAD additional authenticated data |
| 5 | 12 | The random nonce |
| 17 | rest | AES-256-GCM ciphertext and tag over the `KEY=VALUE` text |

### Settings source

`Config::load` records where this run's settings came from, and `status` prints it. The JSON document calls the three sources `imported`, `sealed_store`, and `environment`.

| Source | Meaning |
|---|---|
| `Imported` | A provisioning file was found and imported during this run |
| `Stored` | The sealed store held the settings |
| `Environment` | The environment or `--url` supplied the base URL, and no store was needed |

The ten routes live in the same store, and the environment overrides one route at a time.

## Decisions

Architectural decisions and their tradeoffs are recorded as [Architecture Decision Records](adr/INDEX.md). The records cover provisioning and TLS policy, signed manifests and content releases, the client-credentials token exchange, atomic installs and advisory run locks, the Claude bridge and hourly LaunchAgent, uninstall and removal orders, the admin commands, the diagnostic report, and the dependency set.
