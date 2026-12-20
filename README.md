<h1 align="center">brainmaker</h1>
<p align="center">Keeps <code>~/.brainmaker/content</code> in step with the content API.</p>
<p align="center">
  <img alt="Rust 1.96" src="https://img.shields.io/badge/Rust-1.96-000000?style=for-the-badge&logo=rust&logoColor=white">
</p>
<p align="center">
  <img alt="license: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg">
</p>

`brainmaker` is a single Rust binary. It reads a content hash from an HTTP API, downloads the
matching zip archive when the local copy is out of date, and replaces `~/.brainmaker/content/`
with the extracted result. It also replaces itself with a newer published build when you run
`self-update`. It is not a content editor and not a sync daemon: it runs once per invocation and
exits.

The binary carries no endpoint and no credential. Both arrive in a provisioning file.

It also carries the notes of an operator's Claude to the server. At the end of a session, Claude
writes one note into `~/.brainmaker/outbox/`, and the next `sync` sends it. The server sets the
name on each note from the credential that sent it, and `sync` writes that name to
`~/.brainmaker/operator` for Claude to read.

It also tells the server what it did, so that the admin can see why a client sends no note. Each run
writes one line into `~/.brainmaker/diagnostics.jsonl`, and `sync` sends the new lines with the
state of the machine. That report holds words from fixed lists and numbers, and never a credential,
a path, or the name or the text of a note.

It also removes itself when the administrator orders it, for example when a person leaves the team.
The order is a document that names one client, signed with a key that this binary trusts for
nothing else. The server carries the order and cannot write one.

## Quick start

`brainmaker` needs a provisioning file before it can reach a server. Your administrator issues it.
The build needs Rust 1.96 or later, which `Cargo.toml` declares as `rust-version`. The file
`rust-toolchain.toml` pins the compiler to 1.96.1.

```bash
cargo install --path .
```

The binary lands in `~/.cargo/bin/brainmaker`.

Put the issued `brainmaker.env` next to the binary, then run:

```bash
brainmaker sync
```

The first run prints the import lines, then the content check:

```text
Imported the configuration from ./brainmaker.env
Removed ./brainmaker.env after the import.
Checking the latest content version.
```

The settings are now sealed at `~/.brainmaker/confidential/config.enc`, and the plain file is
gone. Later runs read the sealed copy and need no file.

## Features

| Feature | What it does |
|---|---|
| Hash comparison | Skips the download when `state.json` matches the hash the content route reports |
| No endpoint anywhere but the file | The binary, this repository, and every release asset name no host and no route of a deployment |
| Atomic swap | Extracts to `.staging`, then replaces `content/` with two renames |
| Rollback | Restores the previous `content/` when the second rename fails |
| Zip hardening | Rejects escaping paths and symbolic links; caps one entry at 256 MiB |
| Sealed settings | Stores the endpoints and the client secret AES-256-GCM encrypted, bound to the machine |
| Short-lived tokens | Exchanges the client credentials for a token that the server expires after 10 minutes, and uses a token for one hour at most, whatever lifetime the server names |
| No compiled endpoint | A unit test fails the build if a URL with a host enters `src/config.rs` |
| TLS-only base URL | Refuses a plain-HTTP base URL, except one whose host is this machine |
| Signed updates | Refuses a software manifest without an Ed25519 signature from a compiled-in key |
| Signed content | Refuses a content release that no key in `CONTENT_KEYS` signed, and checks the archive digest before it extracts |
| Replay refusal | Refuses a content release whose signed sequence is not higher than the installed one, unless `sync --force` is given |
| One run at a time | A file lock keeps two installs of the content, or two replacements of the binary, out of one root |
| Three key lists | Content, software, and removal orders verify against separate lists, so a content signer cannot sign a manifest, and neither of the two can remove a client |
| Offline tolerance | Keeps the installed content and exits 0 when the server cannot be reached, so a session still starts |
| Claude bridge | `link` puts the shared skills and the session briefing into `~/.claude`, for every project, and replaces `settings.json` and `CLAUDE.md` through a rename |
| Hourly refresh | On macOS, `link` installs a LaunchAgent that runs `self-update`, then `sync`, every hour |
| Clean removal | `uninstall` removes the bridge and everything brainmaker wrote under the root, and nothing else |
| Removal order | `admin retire <operator>` signs an order for each client of a person who left, and stores it. The next `sync` of each client removes brainmaker from its machine, as `uninstall` does, and reports it. The order says whether the outbox goes too. |
| Self-update | Verifies the SHA-256 and the exact `--version` line before it swaps the binary, including the copy the hook runs |
| Strict options | Refuses an option that has no effect with the command, a value option given twice, and a value that starts with a hyphen |
| Static Linux builds | `x86_64` and `arm64` link against musl, so there is no glibc version floor |
| Outbox | `sync` sends each note from `~/.brainmaker/outbox/` once it has not changed for a minute, with a token of its own scope, and moves it to `sent/` or `rejected/` |
| Upload guard | Push sends regular files only, never through a symbolic link, with a checked name, at most 64 KiB, in UTF-8, with a checked frontmatter |
| Operator name | `sync` asks the server which operator the credential belongs to, and writes the answer to `~/.brainmaker/operator` |
| Admin commands | `admin pull-outbox` collects the notes into a folder with the server's author and flags, `admin status` shows the fleet, and `admin syncs` lists the syncs of an operator |
| Diagnostic report | `sync` sends the state of the machine and the new lines of its run log, at most once in 30 minutes, with the `sync` token. The server never asks for it, and a report that fails changes nothing else. |
| No text in a report | Every value of a report is a word from a fixed list, a bounded number, a content hash, or a version, so a report cannot hold a credential, a path, a URL, or anything of a note |
| Admin diagnosis | `admin diagnose` prints what a client reported and the newest lines of its run log, and names why no note arrives |

## Usage

### Update the content

```bash
brainmaker sync
```

`sync` is the default command, so `brainmaker` alone does the same.

### Read the current state

```bash
brainmaker status
```

`status` prints the root, the content directory, the store path, the settings source, the API base,
the token URL, the credential lengths, the key class, the machine binding of the store, the number
of trusted software keys, of trusted content keys, and of trusted removal keys, the installed hash, the latest hash, the
platform key, and the published version. It then prints the operator name that the last `sync`
wrote, the notes that wait and the notes that were rejected, the age of the last push that sent a
note, and the age of the last diagnostic report that the server stored. It changes nothing.

### Send the notes

At the end of a session, the operator's Claude writes one note into `~/.brainmaker/outbox/`, as
`YYYY-MM-DD-<slug>.md`. `sync` sends every note that has not changed for 60 seconds, after the
content step. To send them now:

```bash
brainmaker push
```

Each note takes one of three ways:

| What happens | Where the note goes |
|---|---|
| The server stores it, or already holds the same bytes | `outbox/sent/<YYYY-MM>/`, the month in which the server received it |
| It breaks a rule here, or the server refuses it with HTTP 400 or 413 | `outbox/rejected/`, beside `<name>.reason.txt` |
| The issuer or the server does not take it, or cannot be reached | It stays in `outbox/`, and the run stops |

A note must be a regular file, never a symbolic link, of at most 64 KiB, in UTF-8. Its frontmatter
starts at the first line, names a `kind` of `fact`, `decision`, `anomaly`, or `question` and a
`domain`, and repeats no key. The server applies the same rules. The name on the note comes from the
server, from the credential that sent it, and never from the note: an `author` line is kept only as
a claim.

`push` asks the issuer for a token with the scope `outbox:write`, and only when a note is ready. A
credential whose issuer client does not have that scope keeps syncing, and its notes stay. `sync`
treats every push failure as a notice and exits 0; `push` exits 1 when a note stays.

### Collect the notes (admin)

The admin who collects the notes runs three more commands. Every one asks the issuer for a token
with the scope `outbox:read`, and the server decides what that token may read.

```bash
brainmaker admin pull-outbox inbox/
brainmaker admin status --json
brainmaker admin syncs gabriele
```

`admin pull-outbox <DIR>` writes each note that waits on the server into `DIR`, which must exist, as
`<YYYY-MM-DD>-<operator>-<name>`. The date is the day the server received the note, in the server's
time zone, and the name starts with the operator's own date, so the file name holds two dates. The
command sets `author` and `review_flags` in the frontmatter from the server's values, whatever the
note says, so the operator can neither choose the name nor clear a flag. It never replaces a file:
a name that holds other bytes gets `-2`, `-3`, and so on. It then marks each note on disk as
collected on the server. A note that cannot be written stays on the server for the next run, and
the command exits 1.

`admin status` prints one line per operator: the last sync, the version, the platform, the notes
that wait on the laptop, and the notes sent in 7 days. Then it prints one line per client that no
operator holds. With `--json`, it prints the fleet in the shape of the admin's brief instead.

`admin syncs <OPERATOR>` prints the syncs of every client of that operator, newest first: the time,
the client ID, the status, the IP address, the platform, the version, and the installed content.
`admin syncs --client <CLIENT-ID>` reads one client. `--limit` sets the number of rows, 50 by
default, and `--json` prints the rows as JSON.

These commands print the client IDs that the server reports. No command prints the credential of
the machine it runs on.

The admin installs from a package with the one-line command, like everyone else, into
`~/.brainmaker`. The admin's issuer client holds `sync` and `outbox:read`, never `publish`, and
`sync` lets the copy run `self-update`. `link` sees that this credential reads the outbox and cannot
send notes, so it connects nothing to Claude, whose briefing is written for operators. It copies the
binary to `~/.brainmaker/bin/brainmaker`, and writes an hourly agent that runs `self-update` alone.
[Let Claude read the content in every session](#let-claude-read-the-content-in-every-session) says
how `link` decides.

One client may hold both roles, with `sync outbox:write outbox:read`. Give both only to a person who
needs both. That person's Claude reads the content as instructions, and could then read every note.
And `pull-outbox` marks each note as collected, so a second admin who runs it takes notes away from
the admin's harvest.

### See why a client sends no note (admin)

A client that syncs and sends no note looks healthy from the server. The causes are on the
machine: the program is too old, `link` never connected Claude, every note broke a rule, or no note
was written. `admin diagnose` shows which one, from the admin's machine:

```bash
brainmaker admin diagnose gabriele
brainmaker admin diagnose --client brainmaker-sync-gabriele --limit 100
```

It prints, for every client of the operator, what the server saw of it, the state that the client
last reported, and the newest lines of its run log:

```text
gabriele  brainmaker-sync-gabriele
  server    last sync 2026-10-05T10:00:03+02:00  version 0.2.0  notes stored 0
  report    received 2026-10-05T10:00:04+02:00  read on the client at 2026-10-05T10:00:02+02:00
  software  0.2.0  darwin-arm64
  content   a377aa94  installed 2026-10-01T09:00:00+02:00  present
  link      hook present  block present  skills 12  agent present
  outbox    waiting 0  rejected 4  sent 0  ignored 0  last push -  operator named
  finding   4 note(s) broke a rule on that machine and moved to rejected/, and none was sent. The run log names the rule: frontmatter (1), kind (3).
  log       2026-10-05T10:00:02+02:00  sync  push.rejected  rule kind  count 3
  log       2026-10-05T10:00:02+02:00  sync  push.rejected  rule frontmatter  count 1
  log       2026-10-05T10:00:02+02:00  sync  content.up_to_date  a377aa94
```

A line that starts with `finding` names a cause. `--limit` sets the lines of the run log for each
client, 20 by default, and `--json` prints everything as JSON. A client older than the diagnostic
report sends none: the command then says so, with the version that the client named at its last
sync. The command asks no client for anything. Each client sends its report itself, and the
command reads what the server stored.

For a retired client with a removal order, a line that starts with `removal` says where the removal
stands, and the finding below it says what to do. See
[Remove brainmaker from another machine](#remove-brainmaker-from-another-machine-admin).

### What the diagnostic report holds

`sync`, `push`, `self-update`, `link`, and `unlink` write one line for each thing that they did
into `~/.brainmaker/diagnostics.jsonl`, the run log. After the outbox steps, `sync` sends a report
to the server: the new lines of the run log, and the state of the machine. It sends one at most
once in 30 minutes. A `link` or an `unlink` that worked cuts that wait to 90 seconds, so the
report soon says what the command changed.

| The report holds | From |
|---|---|
| The version and the platform key of the program | the binary |
| The installed content hash, when it was installed, and whether `content/` is there | `state.json` |
| Whether the `SessionStart` hook and the `CLAUDE.md` block are there, and how many skills are linked | `~/.claude` |
| Whether the hourly agent has its file | `~/Library/LaunchAgents` |
| How many notes wait, were rejected, and were sent, and when the last push sent a note | `outbox/`, `push.json` |
| How many entries in the outbox are not notes: a file with a name that does not end in `.md`, or a folder | `outbox/` |
| Whether the server named an operator | `operator` |
| The new lines of the run log: the command, what it did, and a cause, an HTTP status, a rule, a count, a content hash, or a version | `diagnostics.jsonl` |

Every value is a word from a fixed list, a bounded number, a content hash, or a version. No field
holds free text. The report therefore never holds the client identifier, the client secret, a
token, a URL, a path, the name or the text of a note, the reason beside a rejected note, or an
error message. A failure is named by a word such as `unreachable`, and a rejected note by the rule
that it broke, such as `kind`.

The server never asks for a report, and nothing in its answer changes what `brainmaker` does. Only
the admin reads the reports: no route gives a client a report back. A report that fails prints
nothing and changes no exit code, and its lines go with the next one. The run log stays under
256 KiB: past that size it is cut to its newest 128 KiB.

### Replace the binary

```bash
brainmaker self-update
```

`self-update` installs only a manifest signed by a key in `PUBLIC_KEYS` in
[src/signature.rs](src/signature.rs). A build with an empty list installs nothing, and
`brainmaker status` reports `0 trusted software key(s)` on its `signing` line. See
[Signing keys](#signing-keys).

`sync` applies the same rule to the content, against `CONTENT_KEYS`. A release that no listed key
signed stops before the archive is extracted, and the archive's SHA-256 and size are checked
against the signed values first.

A content release also carries a sequence, and `sync` refuses a release with another hash whose
sequence is not higher than the installed one. The run then exits 1 and the content stays as it
was. To roll one machine back to such a release on purpose, run:

```bash
brainmaker sync --force
```

### Let Claude read the content in every session

```bash
brainmaker link
```

The content ships its own `.claude` directory, and Claude reads a project's `.claude` only when
that project is open. `link` bridges it to user scope, so it applies everywhere:

- One symbolic link per shipped skill, under `~/.claude/skills`.
- A `SessionStart` hook in `~/.claude/settings.json` that runs `sync`, then `session-context`.
- A marked block in `~/.claude/CLAUDE.md` naming the content directory.
- The outbox, `~/.brainmaker/outbox/`, with mode `0700`.
- On macOS, the hourly LaunchAgent that [Keep it current between sessions](#keep-it-current-between-sessions) describes.

Before it writes anything, `link` asks the issuer which of the two outbox scopes the credential
holds. A credential with `outbox:read` and without `outbox:write` is the admin's. For it, `link`
connects nothing to Claude: no skill link, no hook, and no block, and it removes any that an earlier
run wrote. It copies the binary, and writes an agent that runs `self-update` alone. Every other
credential gets the list above, one with both scopes included, and so does a run with no
credential. When the issuer gives no clear answer, `link` stops and changes nothing.

Claude Code runs that hook. Cowork does not run it, so `link` alone does not connect a Cowork
session. In Cowork, link the folder `~/.brainmaker` to a project, and write in the instructions of
that project that Claude must read `content/CLAUDE.md` first and must write the end-of-session note
in `outbox/`. In a Cowork session the home directory is not the home directory of the computer, so
Claude finds the content and the outbox only through the linked folder. The instructions apply only
to work that starts in that project.

`session-context` prints the JSON that hook returns: the shared briefing and the working notes, each
file capped so one growing file cannot crowd out the rest, then the operator name, the outbox path,
and the count of notes that wait and that were rejected. It reads local files only. It is
registered by `link` and is not meant to be run by hand.

`brainmaker unlink` removes all of them. Both commands are idempotent, and neither touches a file it
did not write: a skill name that already exists as a real directory is reported and skipped, and
`unlink` removes only the hook entries that end with `# brainmaker-link`, so a command of yours in
the same group stays.

`link` and `unlink` replace `settings.json` and `CLAUDE.md` through a temporary file and a rename,
so a run that stops part-way leaves the old file whole. A symbolic link stays a link, and an
existing file keeps its mode. A file that cannot be read as text stops the run and stays as it is.
A `CLAUDE.md` that holds a damaged marker pair also stops the run, and the error tells you to
remove the `brainmaker-link` lines by hand.

`link` installs only the `SessionStart` hook. The content's other hooks are written for the vault
as a project, and at user scope they would run on every tool call in every project.

### Run it at the start of every Claude session

`link` writes this `SessionStart` group into `~/.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "\"/Users/you/.brainmaker/bin/brainmaker\" --dir \"/Users/you/.brainmaker\" sync --quiet --no-update-check # brainmaker-link",
            "timeout": 60
          },
          {
            "type": "command",
            "command": "\"/Users/you/.brainmaker/bin/brainmaker\" --dir \"/Users/you/.brainmaker\" session-context # brainmaker-link",
            "timeout": 15
          }
        ]
      }
    ]
  }
}
```

The command names the binary by its full path, because nothing puts `brainmaker` on `PATH`, and
`link` first copies the running binary to `~/.brainmaker/bin/brainmaker` so the path outlives the
archive it was unzipped from. `--dir` names the root, so a link made with `--dir` keeps using it.
A relative `--dir` is made absolute before anything is written. Each path is one double-quoted
shell word, with a backslash before `$`, the backtick, `"`, and `\`. A path that holds a control
character, such as a line break, stops `link`.

`--quiet` keeps a successful run silent. A failed run still prints to stderr and exits 1. A server
that cannot be reached is not a failure while content is installed: the installed content stays,
and the run exits 0 with a notice that `--quiet` hides.
`--no-update-check` drops one HTTP request per session. The hook installs no binary; on macOS the
LaunchAgent below does, and elsewhere you run `self-update` yourself. `self-update` replaces the binary you ran and, when it is another file,
the copy under `~/.brainmaker/bin` too, so the hook never stays on the old version.

### Keep it current between sessions

On macOS, `link` also writes `~/Library/LaunchAgents/it.damac.brainmaker.plist` and loads it. The
agent runs this at minute 0 of every hour, and once at each login:

```sh
date; "/Users/you/.brainmaker/bin/brainmaker" --dir "/Users/you/.brainmaker" self-update --quiet; "/Users/you/.brainmaker/bin/brainmaker" --dir "/Users/you/.brainmaker" sync --quiet --no-update-check
```

So a new signed build reaches every linked Mac within an hour of its promotion, and the content
stays current when no Claude session starts. `sync` runs even when `self-update` fails. The output
goes to `~/.brainmaker/agent.log`: one date line per run, and the errors, if any. On the admin's
Mac, the agent runs `self-update` alone, because no Claude there reads the content.

`unlink` and `uninstall` unload the agent and remove the file. With `--claude-dir`, `link` leaves
the agent alone, so the installer's dry run starts no hourly job; `--agent-dir <PATH>` writes the
file to `PATH` instead, and does not load it. Windows and Linux get no agent.

### Remove brainmaker from this machine

```bash
brainmaker uninstall
```

`uninstall` asks first, then removes brainmaker in this order:

1. What `link` wrote, the LaunchAgent included, exactly as `unlink` removes it.
2. What brainmaker wrote under `~/.brainmaker`: the content, the program copy that the hook runs,
   the state file, the sealed settings, the agent log, the operator file, the push record, the run
   log, the record of the diagnostic report, the five lock files, and any temporary file that a
   stopped run left.
3. `~/.brainmaker` itself, when nothing else is left in it.

The outbox stays, with every note in it, and the run says how many notes were never sent. The root
then stays too, because the outbox is in it.

It removes nothing that brainmaker did not write. Your own skills, hooks, and `CLAUDE.md` text
stay, and a file of yours under the root stays together with the root. When the root exists but
holds neither a `state.json` nor a sealed `confidential/config.enc`, `uninstall` changes nothing,
not even in `~/.claude`, so a mistyped `--dir` removes nothing. When the root is a symbolic link,
the link goes and the directory it names stays.

`--yes` skips the question. Without a terminal to ask on, `uninstall` refuses to run unless
`--yes` is given. It loads no settings, so it also works where the sealed store no longer opens,
and it refuses `--config`, `--keep-config`, and `--url`.

The program you ran stays, unless it is the copy under the root, and the run names its path. A
copy from `cargo install` goes with `cargo uninstall brainmaker`. Restart any open Claude session,
because it keeps the hook that it loaded at its start. The client credentials stay valid on the
server until your administrator revokes them.

### Remove brainmaker from another machine (admin)

A person leaves the team, and the content must not stay on their machine. Revoking the client is
not enough: `sync` then keeps the installed content, and Claude keeps reading it. One command on
the admin's machine removes it:

```bash
brainmaker admin retire gabriele
```

The command shows each client of that person, and asks before it does anything:

```text
This takes brainmaker off the machine of each client below:

  - brainmaker-sync-gabriele  gabriele  last sync 2026-10-06T12:05:00+02:00  version 0.1.10  darwin-arm64

The server retires each client, and gives it no content from now on. At its next
sync, each client removes the content, the sealed settings, the program copy, and
what link wrote into ~/.claude.
The outbox on that machine stays, with every note in it.
This has no way back: a client that received an order is never restored, and a
person who comes back gets a new client.

Retire 1 client(s)? [y/N]
```

On `y`, it signs one removal order for each client, with the removal key at
`~/.brainmaker/removal-signing.key`, and stores it on the server with the admin's own credential.
The server retires each client, and from then on it gives that client no content.

| To | Add |
|---|---|
| Take the outbox away too, with every note in it, sent or not | `--remove-outbox` |
| Retire one client by its ID, registered or not | `--client <CLIENT-ID>` in place of the operator |
| Sign with a key at another path | `--key <PATH>` |
| Skip the question, in a script | `--yes` |

Then wait for the removal, and revoke the client at the issuer after it:

```bash
brainmaker admin diagnose gabriele
```

```text
gabriele  brainmaker-sync-gabriele  retired
  server    last sync 2026-10-06T12:05:00+02:00  version 0.1.10  notes stored 14
  removal   ordered 2026-10-06T12:00:00+02:00  outbox keep  served 2026-10-06T12:05:00+02:00  reported removed 2026-10-06T12:05:01+02:00  root kept  notes unsent 1
  finding   The registry marks this client as retired, so the server refuses its notes.
  finding   brainmaker removed itself from that machine: the client reported it at 2026-10-06T12:05:01+02:00. Its root directory stays, with what brainmaker did not remove: the outbox when the order keeps it, a file that brainmaker did not write, or on Windows the program that ran. 1 note(s) that were never sent stay in its outbox.
```

Revoke only after `reported removed`. A client that the issuer refuses asks the server for
nothing, so it never receives the order, and its content stays.

On that machine, the next `sync` receives the order: at the next Claude session, or within the hour
on a Mac with the hourly agent. It removes what [`uninstall`](#remove-brainmaker-from-this-machine)
removes, with no question, and prints what it did, even with `--quiet`:

```text
The administrator of this brainmaker ordered its removal from this machine.
brainmaker is removed from this machine.
The directory /Users/you/.brainmaker stays, with what brainmaker did not remove.
1 note(s) that were never sent stay in /Users/you/.brainmaker/outbox.
```

What to know before you rely on it:

- A client obeys only an order that a key in `REMOVAL_KEYS` of its own build signed, and only an
  order that names that client. A build with no removal key obeys none, and `admin retire` then
  stops before it stores anything. See
  [The removal key is a third key](#the-removal-key-is-a-third-key).
- Check the list before you answer `y`. A client that the server retired with an order is never
  restored, and its machine removes brainmaker within the hour on a Mac.
- A client older than the first version with removal orders does not know them. It gets no new
  content, keeps what it has, and obeys after it updates. On Windows and Linux nothing updates it
  but a person who runs `self-update`.
- The order has no end date. It removes every later install that carries the same credential. So a
  client ID that received an order is spent: the server never restores it, and a person who comes
  back gets a new client.
- The order removes what brainmaker wrote, where brainmaker wrote it. A copy of the content that a
  person made elsewhere stays, and so does the program file that they downloaded.
- A machine that never starts a Claude session, and has no hourly agent, never asks the server and
  never receives the order.

## Configuration

### Provisioning file

The file is `KEY=VALUE` text. The parser skips blank lines and `#` comments, accepts an `export `
prefix, and strips one pair of matching quotes. It keeps any key it does not read, so a file
written for a later version survives the round trip through the sealed store.

```text
# brainmaker.env - issued by IT, do not share
BRAINMAKER_API_BASE=https://api.example.test/v1/brainmaker
SWETSI_JWT_ENDPOINT=https://api.example.test/swetsi/v1/
SWETSI_CLIENT_ID=the-issued-client-id
SWETSI_CLIENT_SECRET=the-issued-client-secret
```

| Key | Default | Description |
|---|---|---|
| `BRAINMAKER_API_BASE` | none | Required. Base of every API route. Must use `https://`, unless the host is `localhost` or a loopback address. |
| `SWETSI_JWT_ENDPOINT` | none | Base of the OAuth2 routes. The same TLS rule applies. |
| `SWETSI_CLIENT_ID` | none | Client identifier for the token request. It must hold no colon, because HTTP Basic separates the two values with one. |
| `SWETSI_CLIENT_SECRET` | none | Client secret for the token request. |

Supply all three credential keys, or none of them. None of them means `brainmaker` sends no
`Authorization` header, which suits a local test server. A half-configured file fails and names the
missing keys.

`SWETSI_TOKEN`, the static token that earlier versions read, is refused. A file that still carries
it fails with a message that asks for a new file.

### Route names

Ten more keys name the routes. Each one is optional, and an absent key takes the generic default
below. Set all ten to keep the route names of a deployment out of this public repository.

| Key | Default | Joins |
|---|---|---|
| `SWETSI_TOKEN_PATH` | `oauth2/token` | `SWETSI_JWT_ENDPOINT` |
| `BRAINMAKER_CONTENT_LATEST_PATH` | `content/latest` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_CONTENT_ARCHIVE_PATH` | `content/{hash}.zip` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_SOFTWARE_MANIFEST_PATH` | `software/brainmaker` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_SOFTWARE_BINARY_PATH` | `software/brainmaker-{version}-{platform}{ext}` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_OUTBOX_PATH` | `outbox`, then `/<note name>` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_WHOAMI_PATH` | `whoami` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_DIAGNOSTICS_PATH` | `diagnostics` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_ADMIN_OUTBOX_PATH` | `admin/outbox`, and the acknowledgement at `/ack` under it | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_ADMIN_CLIENTS_PATH` | `admin/clients`, and under it one sync log at `/<client_id>/syncs` and the diagnostics of one client at `/<client_id>/diagnostics` | `BRAINMAKER_API_BASE` |

No package carries the two admin keys, the admin's included, so the admin commands use the
defaults. Set a key only for a server that names the admin routes differently.

`brainmaker` substitutes `{hash}`, `{version}`, `{platform}`, and `{ext}`. `{ext}` is `.exe` on
Windows and empty everywhere else.

A route is a path under its base URL, never a whole URL. A value that holds `://`, a `..` segment,
or a space fails at load. A leading `/` is accepted and stripped.

```text
BRAINMAKER_CONTENT_LATEST_PATH=state/current
BRAINMAKER_SOFTWARE_BINARY_PATH=releases/bm-{version}-{platform}{ext}
```

`brainmaker` searches for the file in this order, and imports the first hit:

1. `--config <PATH>`. A path that is not a file is an error, not a silent skip.
2. `$BRAINMAKER_CONFIG`. A path that is not a file is an error.
3. `brainmaker.env`, then `.brainmaker.env`, next to the running binary.
4. `brainmaker.env`, then `.brainmaker.env`, in the working directory, on the first run only.

`brainmaker` never reads a bare `.env`, so running it inside another project cannot import and then
delete that project's file. Once the settings are sealed, it also stops searching the working
directory: the `SessionStart` hook runs inside whatever project is open, and a `brainmaker.env`
there must not replace the sealed settings. To change endpoints later, use steps 1 to 3.

To change endpoints later, issue a new file and have the employee drop it next to the binary. The
next run imports it, overwrites the sealed store, and removes the file.

### Environment variables

| Variable | Default | Description |
|---|---|---|
| `BRAINMAKER_API_BASE` | the sealed value | Base of every API route. The TLS rule above applies to it. |
| `SWETSI_JWT_ENDPOINT` | the sealed value | Base of the OAuth2 routes. The TLS rule above applies to it. |
| `SWETSI_CLIENT_ID` | the sealed value | Client identifier for the token request. |
| `SWETSI_CLIENT_SECRET` | the sealed value | Client secret for the token request. |
| The ten `*_PATH` keys | the sealed value, else the default | One route each. The same rules as above apply. |
| `BRAINMAKER_CONFIG` | unset | Path of the provisioning file to import. |
| `BRAINMAKER_CONFIG_KEY` | a development key | Build-time only. Seals the stored settings. |

Each variable overrides the sealed value for its own key. `brainmaker` checks the merged set, so an
environment variable can complete a stored credential, and an environment variable alone cannot
leave one half configured.

Precedence for the base URL, strongest first: `--url`, then the environment, then the sealed store.

### Authentication

`brainmaker` gets an access token before its first API request:

```text
POST {SWETSI_JWT_ENDPOINT}/{SWETSI_TOKEN_PATH}
Authorization: Basic base64(client_id:client_secret)
Content-Type: application/x-www-form-urlencoded

grant_type=client_credentials&scope=sync
```

The token lasts 10 minutes. `brainmaker` asks for the scope `sync` explicitly, keeps the token in
memory for the run, and stops using it 30 seconds before it expires. The token never reaches the
disk. Every API request then carries `Authorization: Bearer <token>`.

To send a note, `brainmaker` asks for a second token, with `scope=outbox:write`, and only when a note
is ready. It keeps one token per scope for the run. A sync token therefore never carries the right
to write, and an issuer that answers `invalid_scope` stops only the push. The admin commands ask for
`scope=outbox:read`, and an issuer that does not grant it gives the error
`this credential cannot read the outbox`. `link` asks for `scope=outbox:read` and, when the issuer
grants it, for `scope=outbox:write`, to learn whether the credential is the admin's.

The diagnostic report goes with the `sync` token that the run already holds, so it asks the issuer
for nothing more, and a client whose issuer grants `sync` alone can still report.

### Options

| Option | Effect |
|---|---|
| `--force` | With `sync`, download and extract even when the content is up to date, and install a release whose sequence is not higher. With `self-update`, reinstall the same version. |
| `--check` | With `self-update`, report the newer version and install nothing |
| `--no-update-check` | With `sync`, skip the software version check |
| `-y`, `--yes` | With `uninstall` and `admin retire`, do it without asking first |
| `--config <PATH>` | Import the provisioning file at `PATH` |
| `--keep-config` | Do not remove the provisioning file after the import |
| `--dir <PATH>` | Use `PATH` as the root instead of `~/.brainmaker` |
| `--url <URL>` | Use `URL` as the API base |
| `--claude-dir <PATH>` | With `link`, `unlink`, and `uninstall`, write to `PATH` instead of `~/.claude`, and leave the LaunchAgent alone |
| `--agent-dir <PATH>` | With `link`, `unlink`, and `uninstall`, write the LaunchAgent to `PATH` and do not load it |
| `--json` | With `admin status`, `admin syncs`, and `admin diagnose`, print JSON instead of lines |
| `--limit <N>` | With `admin syncs`, print at most `N` rows, from 1 to 1000. Default: 50. With `admin diagnose`, print at most `N` lines of the run log of each client. Default: 20. |
| `--client <CLIENT-ID>` | With `admin syncs`, `admin diagnose`, and `admin retire`, name one client instead of an operator |
| `--remove-outbox` | With `admin retire`, the removal order also removes the outbox on that machine, with every note in it |
| `--key <PATH>` | With `admin retire`, sign with the removal key at `PATH` instead of `~/.brainmaker/removal-signing.key` |
| `-q`, `--quiet` | Print errors only |
| `-h`, `--help` | Print the help text |
| `-V`, `--version` | Print the version |

`--dir` and `--url` let you test against a staging server without touching the real content. `--url`
obeys the same TLS rule as the provisioning file, so a local test server needs an address such as
`http://localhost:8080`.
`--keep-config` leaves the provisioning file in place and prints a warning on every run, because
that file still holds the client secret.

An option that has no effect with the command fails the run and names the option and the command,
for example `sync --check`. A value option given twice fails, and so does a value that starts with
a hyphen, such as `uninstall --dir --yes`. Write a path that starts with a hyphen as `./-name`.

## Documentation

- [Architecture](docs/ARCHITECTURE.md): modules, boundaries, data model, decisions
- [Flow](docs/FLOW.md): the sync, provisioning, and self-update paths
- [API](docs/API.md): the CLI surface and the HTTP routes the server must serve
- [Security](docs/SECURITY.md): trust model, secret handling, input validation

## Build and release

[`.github/workflows/release.yml`](.github/workflows/release.yml) builds five platforms. Each target
builds on its own native runner, so nothing is cross-compiled.

| Platform key | Runner | Rust target | Linking |
|---|---|---|---|
| `darwin-arm64` | `macos-15` | `aarch64-apple-darwin` | dynamic, system libraries |
| `darwin-x86_64` | `macos-15-intel` | `x86_64-apple-darwin` | dynamic, system libraries |
| `linux-x86_64` | `ubuntu-22.04` | `x86_64-unknown-linux-musl` | static |
| `linux-arm64` | `ubuntu-22.04-arm` | `aarch64-unknown-linux-musl` | static |
| `windows-x86_64` | `windows-2022` | `x86_64-pc-windows-msvc` | dynamic, system libraries |

Every job uses the toolchain that `rust-toolchain.toml` pins, so a release is built by the compiler
that tested it.

The compiler is pinned to 1.96.1 in `rust-toolchain.toml`; `rust-version` is 1.96. Every
requirement in `Cargo.toml` is an exact `=` pin with the default features off. `arch.toml` and
`arch.lock` name the version of the engineering standard `arch`, and `arch sync` writes
`.editorconfig`, `.shellcheckrc`, `clippy.toml`, and `rustfmt.toml`. Do not edit those four files
by hand. The lint tables in `Cargo.toml` are `clippy::all` and `clippy::pedantic`.

The workflow signs each macOS build with an ad-hoc signature (`codesign -s -`). Without it, a
binary that arrives over the network does not start on Apple Silicon. Every build job then runs its
own binary with `--version` and compares the output against `Cargo.toml`.

### Signing keys

`brainmaker` installs only a software manifest signed with an Ed25519 key it trusts. Set this up
once, before the first release.

```bash
cargo run --features sign --bin brainmaker-sign -- keygen signing.key
```

The tool writes the private key with mode `0600` and prints the public key. Then:

1. Paste the printed line into `PUBLIC_KEYS` in [src/signature.rs](src/signature.rs), and commit
   it. The public key is public, so it belongs in the repository.
2. Store the contents of `signing.key` in the repository secret `BRAINMAKER_SIGNING_KEY`.
3. Keep `signing.key` off every machine that serves the API, and out of git.

To rotate the key, generate a new pair, put the new public key **first** in `PUBLIC_KEYS`, keep the
old one, and release. Remove the old key only once every client runs a binary that holds the new
one. A manifest verifies when any listed key accepts it.

#### The content key is a second, separate key

Content carries a signature too, and it verifies against `CONTENT_KEYS` rather than `PUBLIC_KEYS`.
Generate it the same way, and put the public half in that second list:

```bash
cargo run --features sign --bin brainmaker-sign -- keygen content-signing.key
```

The two lists exist so that one capability is not the other. The software key signs what replaces
the running executable, and it stays off every server. The content key signs what lands in
`content/`, so whoever publishes content holds it: a deploy host, in practice. With one shared
list, that host could sign a software manifest and replace every binary in the fleet. A unit test
fails the build if a key ever appears in both lists.

Sign an archive after it is built, and publish the envelope with it:

```bash
cargo run --features sign --bin brainmaker-sign -- \
  sign-content content-signing.key content.zip <hash> latest.json
```

`sign-content` writes the time of signing as the sequence. An optional fifth argument names another
whole number. Every client refuses a release whose sequence is not higher than the one it holds.

`brainmaker-sign verify` accepts each shape and names which one it read, so the same command
checks a manifest, a content release, and a removal order. The release also publishes
`brainmaker-sign-<version>-linux-x86_64`, so a deploy host can sign without a Rust toolchain.

#### The removal key is a third key

A removal order verifies against `REMOVAL_KEYS`, a third list. Generate the pair the same way, and
put the public half in that list:

```bash
cargo run --features sign --bin brainmaker-sign -- keygen removal-signing.key
```

Then move `removal-signing.key` to `~/.brainmaker/removal-signing.key` on the machine of the admin
who takes people off the team. `brainmaker admin retire` signs with it there. No command writes
that file, and `uninstall` leaves it. Keep it off every other machine, and out of git.

A build with an empty list obeys no removal order, and `brainmaker status` then reports
`0 trusted removal key(s)`. That is a usable build: leave the list empty when you want no removal
from a distance. The release workflow does not ask for this key.

The key gets a list of its own because it is a capability of its own. It can make one client run
`uninstall`, and it can install nothing. Whoever holds the content key cannot remove a client, and
whoever holds the removal key cannot publish content or software. A unit test fails the build if a
key appears in two lists.

A client obeys an order only from a key in its own build. So add the key, release, and wait until
the fleet runs that release, before the first order. To rotate the key, put the new public key
first in the list and keep the old one, as for the other two lists. Rotate it when the admin who
holds it leaves: the file stays on that person's machine.

### Repository settings the workflow needs

| Kind | Name | Purpose |
|---|---|---|
| Secret | `BRAINMAKER_CONFIG_KEY` | Seals each employee's stored settings. The workflow fails without it. |
| Secret | `BRAINMAKER_SIGNING_KEY` | Signs the software manifest. A run for a `v*` tag fails without it. A run started by hand does not read it. |

The build job also fails when `PUBLIC_KEYS` in `src/signature.rs` is empty, because such a binary
could never install an update, and when `CONTENT_KEYS` is empty, because such a binary could never
install content. On a `v*` tag, the manifest job verifies the signed manifest against `PUBLIC_KEYS`
alone, so a manifest signed with the content key cannot pass that check.

The workflow takes no URL as input, and it publishes none. The manifest carries a version and one
SHA-256 per platform. Each client derives the download address from the base URL and the routes in
its own provisioning file, so the workflow logs, the release notes, and the release assets disclose
nothing about where the API is served.

### Release steps

1. On Forgejo, raise `version` in `Cargo.toml` and `Cargo.lock`, and change `## Unreleased` in
   `CHANGELOG.md` to `## <version> (<date>)` with the notes of that release. Merge the change
   through a pull request.
2. The maintainer tags that commit and pushes `master` and the tag to GitHub, here with a remote
   named `github`: `git tag v0.2.0 && git push github master v0.2.0`. Nothing else is ever pushed
   there. The `preflight` job stops the release when the tag does not name the
   version in `Cargo.toml`, or when `CHANGELOG.md` holds no section for that version.
3. Download the release assets.
4. Upload the five binaries to the software binary route, named exactly as the release names them.
   The client asks for `BRAINMAKER_SOFTWARE_BINARY_PATH` with `{version}`, `{platform}`, and `{ext}`
   filled in, so the served name must match that route.
5. Upload `manifest.signed.json` to the software manifest route **last**. A manifest whose version
   has no binary uploaded yet makes every `self-update` fail.

Serve `manifest.signed.json` byte for byte. The signature covers the exact bytes, so a proxy that
reformats the JSON breaks every client. `manifest.json` is the unsigned copy, kept for reading; do
not publish it.

The `manifest` job creates the GitHub release, whose notes are the section of that version from
`CHANGELOG.md`. The notes are public, so keep endpoints out of that file.

`workflow_dispatch` runs the same jobs as a rehearsal. Such a run signs and publishes nothing,
whatever ref it starts from. Only the push of a `v*` tag starts a run that checks that the signing
key is set, signs the manifest, verifies it, and creates the release.

### Build locally

macOS builds both of its own targets with no extra tooling:

```bash
rustup target add x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin
```

The Linux and Windows targets need a C cross-compiler, because `ring` compiles C. `rustup target
add` alone is not enough. Use the workflow, or install `cargo-zigbuild` or `cross`.

Name each binary `brainmaker-<version>-<platform-key>[.exe]`, put them in one directory, and write
the manifest:

```bash
tools/make-manifest dist 0.2.0
```

The command computes each SHA-256 and writes `dist/manifest.json`. It takes no URL, and the manifest
holds none: each client derives the download address from the base URL and
`BRAINMAKER_SOFTWARE_BINARY_PATH` in its own provisioning file.

That manifest is unsigned, and `brainmaker` refuses an unsigned manifest. Sign it, then check the
result against the keys this revision compiles in:

```bash
cargo run --features sign --bin brainmaker-sign -- sign signing.key dist/manifest.json dist/manifest.signed.json
```

```bash
cargo run --features sign --bin brainmaker-sign -- verify dist/manifest.signed.json $(sed -n '/^pub const PUBLIC_KEYS/,/^];/p' src/signature.rs | grep -Eo '"[0-9a-fA-F]{64}"' | tr -d '"')
```

The command reads the `PUBLIC_KEYS` block alone, as the release workflow does. A grep over the whole
file would also pass the `CONTENT_KEYS` key, and `verify` passes when any key given accepts.

### Building linux-arm64 without an arm64 runner

GitHub's `ubuntu-22.04-arm` runners are free for public repositories and need a paid plan for
private ones. If that job cannot start, cross-compile on the x86_64 runner: set the `linux-arm64`
matrix runner to `ubuntu-22.04`, install `gcc-aarch64-linux-gnu`, target
`aarch64-unknown-linux-gnu`, and set both `CC_aarch64_unknown_linux_gnu` and
`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER` to `aarch64-linux-gnu-gcc`. Then delete that job's
`--version` check, because an arm64 binary does not run on an x86_64 runner. That build links
against glibc, so it will not run on an older distribution.

## Continuous integration

Development happens on Forgejo. `.forgejo/workflows/ci.yml` runs `tools/check` on Linux, only when
a person starts it, and it holds no secret.

GitHub builds releases and does nothing else. `.github/workflows/release.yml` starts on a tag
`v*`, or by hand as a rehearsal that publishes nothing. Its jobs run in this order:

1. `preflight`: on a tag, the tag must name the version in `Cargo.toml`, and `CHANGELOG.md` must
   hold a section for it. Else the release stops.
2. `test`: clippy and the tests, both with `--features sign`, on Linux arm64 (`ubuntu-24.04-arm`),
   macOS arm64 (`macos-15`), and Windows (`windows-2022`). It holds no secret. This is the only
   place that compiles and tests the code for macOS and Windows.
3. `build`: the five platform binaries, only after `preflight` and `test` passed.
4. `manifest`: the manifest, its signature, the check of the signature, and the GitHub release,
   whose notes are the section from `CHANGELOG.md`.

Every job uses the toolchain of `rust-toolchain.toml`. `--features sign` covers
`src/bin/brainmaker-sign.rs`, which a plain `cargo build` skips.

## Project structure

<details>
<summary>Directory layout</summary>

```text
src/                     the crate, one module per concern
src/bin/                 brainmaker-sign.rs, the signing tool; builds only under the sign feature
tools/                   POSIX sh entry points: check, test, fmt, check-docs, make-manifest, release-notes, arch
tests/                   integration tests for the scripts
.forgejo/workflows/      ci.yml, which runs tools/check on Linux when a person starts it
.github/workflows/       release.yml, which builds and publishes a release
build.rs                 declares the BRAINMAKER_CONFIG_KEY rebuild dependency
docs/                    architecture, flow, API, and security documents
CHANGELOG.md             the release notes, one section per version
```
</details>

Module roles are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Contributing

```bash
tools/check
```

`tools/check` is the one gate. It checks the toolchain pin, the shell scripts with `sh -n` and
`shellcheck`, the format with `tools/fmt --check`, clippy with `--features sign` and warnings
denied, the `arch` check, and the tests through `tools/test`. It needs `cargo` with Rust 1.96.1,
`shellcheck`, `shfmt`, and the `arch` program (from `ARCH_BIN`, from `PATH`, or built from a
checkout in `/opt/arch` or `../arch`). Until the documents follow arch, the findings of `arch check`
are printed and do not fail the gate.

`tools/test [filter]` runs all tests with `--features sign`, or only those whose name contains the
filter. `tools/fmt [--check]` formats the Rust code and the shell scripts, or checks them.
`tools/check-docs` runs `arch check-docs` alone.

The unit tests are in `#[cfg(test)]` modules beside the code that they cover. An integration test
for a script is in `tests/`, as `tests/release_notes.rs` is. `--features sign` covers
`src/bin/brainmaker-sign.rs`, which a plain `cargo build` skips. [AGENTS.md](AGENTS.md) holds the
rules of the repository.

A local `cargo build` uses the development key, so a locally built binary cannot open a store
written by a release build, and the reverse also holds. That is the key binding working. Reimport
the provisioning file after you switch binaries.

## License

Copyright (C) 2026 atom7xyz

`brainmaker` is free software: you can redistribute it and modify it under the terms of the GNU
General Public License as published by the Free Software Foundation, either version 3 of the
License, or (at your option) any later version. [LICENSE](LICENSE) holds the full text.

This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without
even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
General Public License for more details.

`Cargo.lock` names 58 crates besides `brainmaker` itself. Every one of them carries a permissive
license that GPL-3 accepts: MIT, Apache-2.0, `Apache-2.0 WITH LLVM-exception`, ISC, BSD-3-Clause,
0BSD, Zlib, Unlicense, Unicode-3.0, or CDLA-Permissive-2.0. List them with:

```bash
cargo tree --format '{p} {l}'
```
