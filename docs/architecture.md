+++
title = "Architecture"
kind = "reference"
aliases = ["architecture", "modules", "boundaries", "data-model"]
verified = 2026-12-20
related = ["INDEX.md", "server-api.md", "flow.md", "security.md", "adr/INDEX.md", "man/brainmaker-sign.md"]
+++

# Architecture

`brainmaker` is one Rust binary. It has no background process, no plugin system, and no local database. The same binary carries the admin commands, which the admin runs on an install like everyone else's. One invocation loads settings, gets one access token for each scope that it needs, makes a bounded number of further HTTP requests, writes the filesystem, and exits. A `sync` makes at most three requests for the content and the software, one for the operator name, one for each note that is ready in the outbox, and one for the diagnostic report, at most once in 30 minutes. `uninstall` is the exception: it loads no settings and opens no socket. A `sync` that receives a removal order stops after the content check, removes brainmaker from the machine, and makes one more request: the removal report.

A second binary, `brainmaker-sign`, builds only under the `sign` feature and never ships. [brainmaker-sign(1)](man/brainmaker-sign.md) documents its commands.

## Components

| Module | Role | Depends on |
|---|---|---|
| `main` | Entry point, command dispatch, all `stdout` output | every module |
| `cli` | Argument parsing, the check that each option applies to the command, and the help text | none |
| `config` | Settings load, the import check, the root and every path under it (`Layout`), route and URL building, credential checks, size limits, hash validation | `auth`, `provision`, `secretstore`, `url` |
| `auth` | The OAuth2 client-credentials exchange, the bound on the token lifetime, the access token cache with one token per scope, and the `invalid_scope` error | `cause`, `config`, `remote`, `ureq` |
| `url` | URL origin parsing, and the rule that a base URL must use TLS | none |
| `provision` | Provisioning file discovery, parsing, validation | `url` |
| `secretstore` | Seal and open the stored settings, report what binds them to the machine, restrict file modes | `ring` |
| `remote` | HTTP GET as text, streamed download to a file, the signed content release, the note upload, `whoami`, the upload of the diagnostic report and of the removal report, the removal order that a `410` answer to the content check carries, and the removal of control characters from server text | `auth`, `cause`, `config`, `digest`, `removal`, `signature`, `ureq` |
| `outbox` | The note rules and the word for each one, the checks of the upload path, push, the moves to `sent/` and `rejected/`, the counts, the report headers, and the operator file | `auth`, `cause`, `config`, `lock`, `remote`, `selfupdate`, `state` |
| `diagnostics` | The run log, the state of the machine, the words that a report may hold, the checks of the upload path, and the send with its interval and its record | `auth`, `cause`, `config`, `link`, `lock`, `outbox`, `remote`, `schedule`, `selfupdate`, `state`, `sync` |
| `cause` | The cause of a failure as one word from a fixed list, carried by an error whose text does not change | `auth`, `ureq` |
| `admin` | The admin commands: `pull-outbox` with its frontmatter stamp and its no-replace write, the fleet view and the admin's shape of it, the merged sync log, `diagnose` with its findings and with the removal of a retired client, and `retire`, which signs a removal order for each client of a person and stores it | `auth`, `cause`, `config`, `diagnostics`, `link`, `lock`, `outbox`, `remote`, `removal`, `selfupdate`, `version` |
| `sync` | Version compare, install, directory swap, and the removal order that it hands to `main` in place of an install | `archive`, `cause`, `config`, `digest`, `lock`, `outbox`, `remote`, `removal`, `state` |
| `archive` | Zip extraction and its safety checks | `config`, `zip` |
| `state` | `state.json` read and atomic write | `serde_json` |
| `lock` | The install lock and the update lock, which keep two runs out of one root | none |
| `selfupdate` | Envelope and manifest parse, checksum, binary swap | `config`, `digest`, `link`, `lock`, `remote`, `signature`, `version` |
| `signature` | Ed25519 check of a manifest, a content release, or a removal order, and the three trusted key lists | `cause`, `ring` |
| `digest` | SHA-256 over a file, and the checked form of a digest string | `ring` |
| `link` | Bridge the synced content into `~/.claude`, the outbox directory, the session context, the shell quoting of the hook command, the binary copy under the root, the role check that leaves the admin's Claude unconnected, and the read of which pieces of the bridge are there | `auth`, `config`, `outbox`, `schedule`, `serde_json` |
| `schedule` | Write, load, unload, and remove the hourly macOS LaunchAgent | none |
| `version` | Version string comparison and validation | none |
| `uninstall` | Remove the bridge, what `brainmaker` wrote under the root, and then the root. The outbox stays, unless a removal order says that it goes. | `config`, `link`, `outbox`, `schedule`, `secretstore`, `state` |
| `removal` | The removal order: the checks that decide whether this client obeys one, the removal itself through `uninstall`, the removal report, and the signer that `admin retire` signs an order with | `auth`, `cause`, `config`, `diagnostics`, `lock`, `remote`, `signature`, `sync`, `uninstall`, `ring` |

`testutil` is built for tests alone; it holds a loopback HTTP server, a signer whose key a test trusts, and a zip builder. The server records the headers and the body of each request, sends response headers, gives a route a list of replies, and answers the token route by the scope that the form asks for.

## Module graph

```mermaid
graph LR
    main --> cli
    main --> config
    main --> sync
    main --> selfupdate
    main --> link
    main --> state
    main --> uninstall
    main --> outbox
    main --> admin
    main --> diagnostics
    main --> removal
    removal --> auth
    removal --> cause
    removal --> diagnostics
    removal --> lock
    removal --> remote
    removal --> signature
    removal --> sync
    removal --> uninstall
    remote --> removal
    sync --> removal
    admin --> removal
    admin --> remote
    admin --> lock
    admin --> outbox
    admin --> diagnostics
    diagnostics --> auth
    diagnostics --> cause
    diagnostics --> link
    diagnostics --> lock
    diagnostics --> outbox
    diagnostics --> remote
    diagnostics --> state
    diagnostics --> sync
    remote --> cause
    auth --> cause
    sync --> cause
    signature --> cause
    outbox --> cause
    config --> auth
    config --> provision
    config --> secretstore
    config --> url
    provision --> url
    auth --> remote
    sync --> archive
    sync --> lock
    sync --> remote
    sync --> state
    sync --> outbox
    outbox --> auth
    outbox --> lock
    outbox --> remote
    outbox --> state
    selfupdate --> remote
    selfupdate --> signature
    selfupdate --> version
    selfupdate --> link
    selfupdate --> lock
    remote --> config
    remote --> auth
    link --> auth
    link --> config
    link --> outbox
    uninstall --> config
    uninstall --> link
    uninstall --> outbox
    uninstall --> secretstore
    uninstall --> state
```

## Boundaries

These boundaries separate the trusted code from data it does not control.

| Boundary | Crossed by | Enforced in |
|---|---|---|
| Network to disk | The content hash, the zip archive, the software manifest, the replacement binary | `signature::verify`, `config::validate_hash`, `archive::extract`, `version::validate`, `Build::checksum` |
| Network to disk | The operator name, and the month and the reason in the answer to a note | `outbox::update_operator`, which writes only a name that matches the operator rule; `received_month`, which gives `unknown` for any other shape; `remote::printable` |
| Disk to network | The notes in the outbox | `outbox::check` and `read_capped`: a regular file and no symbolic link, the name rule, the 64 KiB cap, UTF-8, the frontmatter rules, and 60 seconds with no change |
| Network to disk | The notes that `admin pull-outbox` writes | `admin::place`, which checks every value again and the SHA-256 of the text; `admin::stamp`; `admin::write_new`, which never replaces a file |
| Disk to network | The run log and the state of the machine, in the diagnostic report | `diagnostics::read_log`: a regular file and no symbolic link, each line parsed into an `Event` whose words come from fixed lists, and `Event::is_valid` on every value. `diagnostics::state` builds the state from typed values. No byte of a file goes into the report as it stands. |
| Network to the terminal | The diagnostics that `admin diagnose` prints | A typed parse that refuses a field or a word it does not know, and `admin::check_diagnostics` on the client ID, each time, each version, and each content hash |
| Network to disk | The removal order, which makes the client remove brainmaker from its machine | `removal::read`: `signature::verify_removal` over the served bytes, against `REMOVAL_KEYS`; a typed parse that refuses a field it does not know; the one order word; and the signed client ID against the identifier of this client |
| Network to the terminal | The removal that `admin diagnose` prints | A typed parse that refuses a field or a word it does not know, and `admin::removal_of` on the client ID and on each time |
| Network to a header | The access token | `auth::check_token`, which refuses a token that holds a control character |
| Provisioning file to store | The endpoints and the client credentials | `provision::parse`, `Settings::validate`, `provision::check_credential_set`, `url::check_base_url`, `Credentials::new` |
| Store to process | The sealed settings | `secretstore::open`, which authenticates the file before it returns bytes |

Only `remote` and `auth` open a socket, and both build the agent through `remote::build_agent`, so one place sets the timeouts and the user agent. Two places hold key material: `secretstore` holds the key that seals the settings, and `removal::Signer` holds the admin's removal key, which it reads from a file and never writes. Only `url` reads the scheme, host, and port of a URL, so both base-URL checks cannot drift apart. Only `main` prints to `stdout`; every other module reports through `anyhow::Result` or through the injected `log` closure.

## Data model

### On-disk layout

```text
~/.brainmaker/
├── agent.log           the LaunchAgent's output: a date line per run, and errors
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
├── .update.lock        the update lock that self-update holds
└── state.json          {"hash": "...", "updated_at_unix": ..., "sequence": ...}
```

`bin/brainmaker` appears only after `link` has run. `unlink` leaves it in place, because removing the file a running hook names would break a session that is already open. `uninstall` removes it, together with everything else in this tree that `brainmaker` wrote.

`brainmaker` also creates `.staging/`, `.trash/`, and `.download.zip` under the root while it works, and removes all three before it exits, on success and on failure alike. `content/` is replaced on every update, so keep your own files elsewhere. `sync` holds an exclusive lock on `.lock` while it installs, and `self-update` holds one on `.update.lock` while it replaces the program. Both files stay in the root between runs, and `uninstall` removes them.

`operator` and `push.json` are written through a temporary file, `operator.tmp` and `push.json.tmp`, and a rename. `push.json` is the only file that push writes besides the notes it moves: push never writes `state.json`, whose only writer is `sync` under `.lock`.

`diagnostics.json` is written the same way, through `diagnostics.json.tmp`. `diagnostics.jsonl` grows by one append for each run, and a cut writes its newest part through `diagnostics.jsonl.tmp` and a rename.

`self-update` writes `.brainmaker-probe-<pid>`, `.brainmaker-update-<pid>`, and `.brainmaker-old` beside the binary, and removes them before it exits. On Windows the last two carry the `.exe` suffix. A run that is killed cannot remove its files, so the next `self-update` removes every `.brainmaker-probe-*` and `.brainmaker-update-*` file in that directory once it holds the update lock. It leaves every other file there as it is.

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

[Server HTTP API](server-api.md#diagnostic-report) lists every word. The file stays under 256 KiB: a run that takes it past that size cuts it to its newest 128 KiB. A line that is not of this shape is never sent.

### `diagnostics.json`

| Field | Type | Meaning |
|---|---|---|
| `last_attempt_at_unix` | integer | Seconds since the Unix epoch at the last try to send a report. A `link` or an `unlink` that worked moves it back, so that the next report is due 90 seconds later. |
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

`Config::load` records where this run's settings came from, and `status` prints it.

| Source | Meaning |
|---|---|
| `Imported` | A provisioning file was found and imported during this run |
| `Stored` | The sealed store held the settings |
| `Environment` | The environment supplied the base URL, and no store was needed |

The ten routes live in the same store, and the environment overrides one route at a time.

## Decisions

Architectural decisions and their tradeoffs are recorded as [Architecture Decision Records](adr/INDEX.md). The records cover provisioning and TLS policy, signed manifests and content releases, the client-credentials token exchange, atomic installs and advisory run locks, the Claude bridge and hourly LaunchAgent, uninstall and removal orders, the admin commands, the diagnostic report, and the dependency set.
