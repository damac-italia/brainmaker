+++
title = "Operator guide"
kind = "guide"
aliases = ["guide", "operator", "admin", "sync", "outbox", "uninstall", "retire", "link"]
verified = 2026-12-25
related = ["INDEX.md", "releasing.md", "server-api.md", "man/brainmaker.md", "man/brainmaker.env.md", "flow.md", "security.md"]
+++

# Operator guide

`brainmaker` is a single Rust binary. It reads a content hash from an HTTP API,
downloads the matching zip archive when the local copy is out of date, and
replaces `~/.brainmaker/content/` with the extracted result. It also replaces
itself with a newer published build when you run `self-update`. It is not a
content editor and not a sync daemon: it runs once per invocation and exits.

The binary carries no endpoint and no credential. Both arrive in a provisioning
file. The binary, this repository, and every release asset name no host and no
route of a deployment. A unit test fails the build if a URL with a host enters the configuration
module, the authentication module, or the CLI help text.

It also carries the notes of an operator's Claude to the server. At the end of a
session, Claude writes one note into `~/.brainmaker/outbox/`, and the next
`sync` sends it. The server sets the name on each note from the credential that
sent it, and `sync` writes that name to `~/.brainmaker/operator` for Claude to
read.

It also tells the server what it did, so that the admin can see why a client
sends no note. Each run writes one line into `~/.brainmaker/diagnostics.jsonl`,
and `sync` sends the new lines with the state of the machine. That report holds
words from fixed lists and numbers, and never a credential, a path, or the name
or the text of a note.

It also removes itself when the administrator orders it, for example when a
person leaves the team. The order is a document that names one client, signed
with a key that this binary trusts for nothing else. The server carries the
order and cannot write one. Content, software, and removal orders verify against
separate key lists, so a content signer cannot sign a manifest, and neither of
the two can remove a client.

Architecture, flow, API, and security references are in
[architecture](architecture.md), [flow](flow.md),
[server-api](server-api.md), and [security](security.md).

## How the content is updated

A content install compares the hash the content route reports with the hash in
`state.json` and skips the download when they match. Otherwise it downloads the
archive, verifies the SHA-256 and size against the signed values, and extracts it
into `.staging`. The archive must be signed by a key in `CONTENT_KEYS`; a
release that no listed key signed stops before extraction. Zip extraction
rejects paths that escape the directory and rejects symbolic links, and caps one
entry at 256 MiB.

The new tree replaces `content/` with two renames. The old tree is kept until
the new one is in place: when the second rename fails, `sync` restores the
previous `content/`, and when a run is stopped between the two, the next
`sync` restores it. A content release also carries a
sequence, and `sync` refuses a release with another hash whose sequence is not
higher than the installed one. The run then exits 1 and the content stays as it
was. To roll one machine back to such a release on purpose, run:

```bash
brainmaker sync --force
```

A file lock keeps two installs of the content, or two replacements of the
binary, out of one root. When the server cannot be reached and content is
installed, `sync` keeps the installed content and exits 0, so a Claude session
still starts.

## First run and provisioning

`brainmaker` needs a provisioning file before it can reach a server. Your
administrator issues it.

Start with the published program. Your administrator gives it to you, or you
download the build of your platform from the GitHub release of this repository.
The file is named `brainmaker-<version>-<platform>`, with `.exe` at the end on
Windows, and [the release guide](releasing.md#release-targets) lists the
platforms. Rename it to `brainmaker`, or to `brainmaker.exe` on Windows. On
macOS and Linux, make it executable:

```bash
chmod +x brainmaker
```

Put the issued `brainmaker.env` next to the program, then run this in that
directory:

```bash
./brainmaker sync
```

The first run prints the import lines, then the content check:

```text
Imported the configuration from ./brainmaker.env
Removed ./brainmaker.env after the import.
Checking the latest content version.
```

The settings are now sealed at `~/.brainmaker/confidential/config.enc`, and the
plain file is gone. Later runs read the sealed copy and need no file. The sealed
store is AES-256-GCM encrypted and bound to the machine. The base URL must use
`https://`, except for `localhost` or a loopback address, which are accepted for
a local test server.

People who work on brainmaker can build it from a checkout with
`cargo install --path .`, which puts the program at `~/.cargo/bin/brainmaker`.
The build needs Rust 1.100 or later, which `Cargo.toml` declares as
`rust-version`, and `rust-toolchain.toml` pins the compiler to 1.100.1. Such a
build seals the settings with the public development key, and `brainmaker status`
shows `development` in the row `key`. A published build cannot open that store,
and a source build cannot open the store of a published build. `self-update`
replaces a source build with a published one and does not compare the keys. So do
not give an issued provisioning file to a source build, because the import
deletes the file. If you must, use `--keep-config`, which keeps the file for the
published build.

`brainmaker` searches for the provisioning file in this order and imports the
first hit:

1. `--config <PATH>`. A path that is not a file is an error, not a silent skip.
2. `$BRAINMAKER_CONFIG`. An empty value counts as absent, and a path that is not a file is an error.
3. `brainmaker.env`, then `.brainmaker.env`, next to the running binary.
4. `brainmaker.env`, then `.brainmaker.env`, in the working directory, on the
   first run only.

`brainmaker` never reads a bare `.env`, so running it inside another project
cannot import and then delete that project's file. Once the settings are sealed,
it also stops searching the working directory: the `SessionStart` hook runs
inside whatever project is open, and a `brainmaker.env` there must not replace
the sealed settings. To change endpoints later, issue a new file and have the
employee drop it next to the binary. The next run imports it, overwrites the
sealed store, and removes the file.

Each environment variable overrides the sealed value for its own key.
`brainmaker` checks the merged set, so an environment variable can complete a
stored credential, and an environment variable alone cannot leave one half
configured. Precedence for the base URL, strongest first: `--url`, then the
environment, then the sealed store.

The provisioning file format, all route keys, the environment variables, and the
full CLI options are in [brainmaker.env(5)](man/brainmaker.env.md) and
[brainmaker(1)](man/brainmaker.md). Keep these operational details in mind:

- `--dir` and `--url` let you test against a staging server without touching
  the real content. `--url` obeys the same TLS rule as the provisioning file, so
  a local test server needs an address such as `http://localhost:8080`.
- `--keep-config` leaves the provisioning file in place and prints a warning on
  every run, because that file still holds the client secret.
- An option that has no effect with the command fails the run and names the
  option and the command, for example `sync --check`. A value option given twice
  fails, and so does a value that starts with a hyphen, such as
  `uninstall --dir --yes`. Write a path that starts with a hyphen as
  `./-name`.

`brainmaker` gets an access token before its first API request, asks for the
scope `sync` explicitly, keeps the token in memory for the run, and stops using
it 30 seconds before it expires. The server expires the token after 10 minutes,
and `brainmaker` uses a token for one hour at most, whatever lifetime the
server names. The token never reaches the disk. To send a
note, it asks for a second token with `scope=outbox:write`, and only when a note
is ready; an issuer that answers `invalid_scope` stops only the push. The admin
commands ask for `scope=outbox:read`, and an issuer that does not grant it gives
the error `this credential cannot read the outbox`. `link` asks for
`scope=outbox:read` and, when the issuer grants it, for `scope=outbox:write`,
to learn whether the credential is the admin's. The diagnostic report goes with
the `sync` token that the run already holds, so a client whose issuer grants
`sync` alone can still report.

## Operator workflows

### Update the content

```bash
brainmaker sync
```

`sync` is the default command, so `brainmaker` alone does the same. After the
content step it asks the server which operator the credential belongs to and
writes the answer to `~/.brainmaker/operator`, sends the notes, and sends the
diagnostic report when one is due. When the server answers with a removal order
for this client, `sync` removes brainmaker from the machine instead; see
[Retire a person's clients](#retire-a-persons-clients).

`--force` makes `sync` download and extract even when the content is up to
date, and install a release whose sequence is not higher. `--no-update-check`
skips the software version check.

### Read the current state

```bash
brainmaker status
```

`status` prints the root, the content directory, the store path, the settings
source, the API base, the token URL, the credential lengths, the key class, the
machine binding of the store, the number of trusted software keys, of trusted
content keys, and of trusted removal keys, the installed hash, the latest hash,
the platform key, and the published version. It then prints the operator name
that the last `sync` wrote, the notes that wait and the notes that were
rejected, the age of the last push that sent a note, and the age of the last
diagnostic report that the server stored. It changes nothing.

A script reads the same facts from one JSON document. This prints `up_to_date`
on a machine that holds the latest content:

```bash
brainmaker status --json | jq -r .content.state
```

The command exits 0 also when the server cannot be reached, and the state is
then `cannot_check`, so test the word and not the exit code. The document names
no address and no operator. `--endpoints` adds the two URLs and the text of a
failed check. [brainmaker(1)](man/brainmaker.md#status-json) lists every field
and every word.

### Send the notes

At the end of a session, the operator's Claude writes one note into
`~/.brainmaker/outbox/`, as `YYYY-MM-DD-<slug>.md`. `sync` sends every note
that has not changed for 60 seconds, after the content step. To send them now:

```bash
brainmaker push
```

Each note takes one of three ways:

| What happens | Where the note goes |
|---|---|
| The server stores it, or already holds the same bytes | `outbox/sent/<YYYY-MM>/`, the month in which the server received it |
| It breaks a rule here, or the server refuses it with HTTP 400 or 413 | `outbox/rejected/`, beside `<name>.reason.txt` |
| It changes while it is read or sent | It stays in `outbox/`, and waits for the next run |
| The issuer or the server does not take it, or cannot be reached | It stays in `outbox/`, and the run stops |

A note must be a regular file, never a symbolic link, of at most 64 KiB, in
UTF-8. Its frontmatter starts at the first line, names a `kind` of `fact`,
`decision`, `anomaly`, or `question` and a `domain`, and repeats no key. The
server applies the same rules. The name on the note comes from the server, from
the credential that sent it, and never from the note: an `author` line is kept
only as a claim.

`push` asks the issuer for a token with the scope `outbox:write`, and only
when a note is ready. A credential whose issuer client does not have that scope
keeps syncing, and its notes stay. `sync` treats every push failure as a notice
and exits 0; `push` exits 1 when a note stays.

### A note was rejected

A note moves to `~/.brainmaker/outbox/rejected/` when it breaks a rule here
or the server refuses it, beside `<name>.reason.txt`. Claude reports rejected
notes at the start of a session and can do this work. To correct one yourself:

1. Look in `~/.brainmaker/outbox/rejected/` and read `<name>.reason.txt`.
2. Correct the note. The usual causes are a missing `kind`, a `kind` outside
   `fact`, `decision`, `anomaly`, and `question`, and no `---` on the first
   line.
3. Save the corrected copy in `~/.brainmaker/outbox/` under a valid name that
   no file there has; it may be the name the note had.
4. Wait 60 seconds and run `brainmaker push`, or let the next `sync` send it.
5. When the corrected copy is in `~/.brainmaker/outbox/sent/`, remove the
   rejected note and its `.reason.txt`.

An empty note has nothing to send: remove it and its `.reason.txt`.

A valid note, `2026-01-31-invoice-dates.md`, looks like this:

```markdown
---
kind: fact
domain: billing
---

# Invoice dates

An invoice carries the date of the delivery.
```

Nothing left in `rejected/` stops a corrected note from being sent.

### Replace the binary

```bash
brainmaker self-update
```

`self-update` installs only a manifest signed by a key in `PUBLIC_KEYS` in
`src/signature.rs`. A build with an empty list installs nothing, and
`brainmaker status` reports `0 trusted software key(s)` on its `signing` line.
`self-update` verifies the SHA-256 and the exact `--version` line before it
swaps the binary, including the copy that the hook runs. It replaces the binary
you ran and, when it is another file, the copy under `~/.brainmaker/bin` too, so
the hook never stays on the old version. `--check` reports a newer version and
installs nothing; `--force` reinstalls the same version.

The workflow and key setup are in [releasing](releasing.md). `sync` applies the
same signing rule to content against `CONTENT_KEYS`. A release that no listed
key signed stops before the archive is extracted, and the archive's SHA-256 and
size are checked against the signed values first.

### Let Claude read the content in every session

```bash
brainmaker link
```

The content ships its own `.claude` directory, and Claude reads a project's
`.claude` only when that project is open. `link` bridges it to user scope, so
it applies everywhere:

- One symbolic link per shipped skill, under `~/.claude/skills`. `sync`
  keeps these links in line with each release, adding a link for a new skill
  and removing one for a dropped skill, when the `SessionStart` hook of this
  root is in `settings.json`.
- A `SessionStart` hook in `~/.claude/settings.json` with two commands,
  `sync` and `session-context`, which Claude Code starts in parallel.
- A marked block in `~/.claude/CLAUDE.md` naming the content directory.
- The outbox, `~/.brainmaker/outbox/`, with mode `0700`.
- On macOS, the hourly LaunchAgent described in [Keep it current between
  sessions](#keep-it-current-between-sessions).

Before it writes anything, `link` asks the issuer which of the two outbox
scopes the credential holds. A credential with `outbox:read` and without
`outbox:write` is the admin's. For it, `link` connects nothing to Claude: no
skill link, no hook, and no block, and it removes any that an earlier run wrote.
It copies the binary, and writes an agent that runs `self-update` alone. Every
other credential gets the list above, one with both scopes included, and so does
a run with no credential. When the issuer gives no clear answer, `link` stops
and changes nothing.

`session-context` prints the JSON that the hook returns. The whole text stays
within the 10,000 characters that Claude Code takes from a hook, so Claude
Code puts the whole text in front of Claude, not only a preview. The header
and the outbox section come first, and the content files share the room left
in order: the briefing, then the working notes. A briefing of about 6,000
bytes or less fits beside the outbox section, even with rejected notes, and
reaches Claude with no extra read; a file that does not fit is cut at a line
end and its notice says where to read on. It reads local files only. Before
it reads a file, it looks up to 500 ms for a running `sync` and waits for it,
at most 10 seconds in total. With no `sync` running it takes 500 ms longer. It is registered by
`link` and is not meant to be run by hand. See
[brainmaker(1)](man/brainmaker.md#session-context-output) for the order of the
files, the limit, and the exception for a long installation path.

#### Cowork

Claude Code runs the hook. Cowork does not run it, so `link` alone does not
connect a Cowork session. In Cowork, link the folder `~/.brainmaker` to a
project, and write in the instructions of that project that Claude must read
`content/CLAUDE.md` first and must write the end-of-session note in `outbox/`.
In a Cowork session the home directory is not the home directory of the
computer, so Claude finds the content and the outbox only through the linked
folder. The instructions apply only to work that starts in that project.

#### The SessionStart hook and session-context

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

The command names the binary by its full path, because nothing puts
`brainmaker` on `PATH`, and `link` first copies the running binary to
`~/.brainmaker/bin/brainmaker` so the path outlives the archive it was unzipped
from. `--dir` names the root, so a link made with `--dir` keeps using it. A
relative `--dir` is made absolute before anything is written. Each path is one
double-quoted shell word, with a backslash before `$`, the backtick, `"`, and
`\`. A path that holds a control character, such as a line break, stops
`link`.

`--quiet` keeps a successful run silent. A failed run still prints to stderr
and exits 1. A server that cannot be reached is not a failure while content is
installed: the installed content stays, and the run exits 0 with a notice that
`--quiet` hides. `--no-update-check` drops one HTTP request per session. The
hook installs no binary; on macOS the LaunchAgent below does, and elsewhere you
run `self-update` yourself.

`link` installs only the `SessionStart` hook. The content's other hooks are
written for the vault as a project, and at user scope they would run on every
tool call in every project.

#### Keep it current between sessions

On macOS, `link` also writes
`~/Library/LaunchAgents/it.damac.brainmaker.plist` and loads it. The agent
runs this at minute 0 of every hour, and once at each login:

```sh
date; "/Users/you/.brainmaker/bin/brainmaker" --dir "/Users/you/.brainmaker" self-update --quiet; "/Users/you/.brainmaker/bin/brainmaker" --dir "/Users/you/.brainmaker" sync --quiet --no-update-check
```

So a new signed build reaches every linked Mac within an hour of its promotion,
and the content stays current when no Claude session starts. `sync` runs even
when `self-update` fails. The output goes to `~/.brainmaker/agent.log`: one
date line per run, and the errors, if any. At the start of each `sync` the log
is cut in place to its last 256 KiB, from a line start, whenever it is over
1 MiB. On the admin's Mac, the agent runs
`self-update` alone, because no Claude there reads the content.

`unlink` and `uninstall` unload the agent and remove the file. With
`--claude-dir`, `link` leaves the agent alone, so the installer's dry run
starts no hourly job; `--agent-dir <PATH>` writes the file to `PATH` instead,
and does not load it. Windows and Linux get no agent.

#### unlink

`brainmaker unlink` removes all of them. Both `link` and `unlink` are
idempotent, and neither touches a file it did not write: a skill name that
already exists as a real directory is reported and skipped, and `unlink`
removes only the hook entries that end with `# brainmaker-link`, so a command
of yours in the same group stays.

`link` and `unlink` replace `settings.json` and `CLAUDE.md` through a
temporary file and a rename, so a run that stops part-way leaves the old file
whole. A symbolic link stays a link, and an existing file keeps its mode. A file
that cannot be read as text stops the run and stays as it is. A `CLAUDE.md`
that holds a damaged marker pair also stops the run, and the error tells you to
remove the `brainmaker-link` lines by hand.

### Remove brainmaker from this machine

```bash
brainmaker uninstall
```

`uninstall` asks first, then removes brainmaker in this order:

1. What `link` wrote, the LaunchAgent included, exactly as `unlink` removes
   it.
2. What brainmaker wrote under `~/.brainmaker`: the content, the program copy
   that the hook runs, the state file, the sealed settings, the agent log, the
   operator file, the push record, the run log, the record of the diagnostic
   report, the six lock files, and any temporary file that a stopped run left.
3. `~/.brainmaker` itself, when nothing else is left in it.

The outbox stays, with every note in it, and the run says how many notes were
never sent. The root then stays too, because the outbox is in it.

It removes nothing that brainmaker did not write. Your own skills, hooks, and
`CLAUDE.md` text stay, and a file of yours under the root stays together with
the root. When the root exists but holds neither a `state.json` nor a sealed
`confidential/config.enc`, `uninstall` changes nothing, not even in
`~/.claude`, so a mistyped `--dir` removes nothing. When the root is a
symbolic link, the link goes and the directory it names stays.

`--yes` skips the question. Without a terminal to ask on, `uninstall` refuses
to run unless `--yes` is given. It loads no settings, so it also works where
the sealed store no longer opens, and it refuses `--config`, `--keep-config`,
and `--url`. `--claude-dir <PATH>` removes what `link` wrote from `PATH` instead
of `~/.claude`, and leaves the LaunchAgent alone. `--agent-dir <PATH>` removes the
LaunchAgent file from `PATH` and does not unload it.

The program you ran stays, unless it is the copy under the root, and the run
names its path. A copy from `cargo install` goes with
`cargo uninstall brainmaker`. Restart any open Claude session, because it keeps
the hook that it loaded at its start. The client credentials stay valid on the
server until your administrator revokes them.

## Admin workflows

The admin installs from a package with the one-line command, like everyone
else, into `~/.brainmaker`. The admin's issuer client holds `sync` and
`outbox:read`, never `publish`, and `sync` lets the copy run `self-update`.
`link` sees that this credential reads the outbox and cannot send notes, so it
connects nothing to Claude, whose briefing is written for operators. It copies
the binary to `~/.brainmaker/bin/brainmaker`, and writes an hourly agent that
runs `self-update` alone.

The admin commands ask the issuer for a token with the scope `outbox:read`,
and the server decides what that token may read. These commands print the client
IDs that the server reports. No command prints the credential of the machine it
runs on.

One client may hold both roles, with `sync outbox:write outbox:read`. Give both
only to a person who needs both. That person's Claude reads the content as
instructions, and could then read every note. And `pull-outbox` marks each note
as collected, so a second admin who runs it takes notes away from the admin's
harvest.

### Collect the notes

```bash
brainmaker admin pull-outbox inbox/
brainmaker admin status --json
brainmaker admin syncs example
```

`admin pull-outbox <DIR>` writes each note that waits on the server into
`DIR`, which must exist, as `<YYYY-MM-DD>-<operator>-<name>`. The date is the
day the server received the note, in the server's time zone, and the name starts
with the operator's own date, so the file name holds two dates. The command sets
`author` and `review_flags` in the frontmatter from the server's values,
whatever the note says, so the operator can neither choose the name nor clear a
flag. It never replaces a file: a name that holds other bytes gets `-2`, `-3`,
and so on. It then marks each note on disk as collected on the server. A note
that cannot be written stays on the server for the next run, and the command
exits 1.

### View the fleet and sync history

`admin status` prints one line per operator: the last sync, the version, the
platform, the notes that wait on the laptop, and the notes sent in 7 days. Then
it prints one line per client that no operator holds. With `--json`, it prints
the fleet in the shape of the admin's brief instead.

`admin syncs <OPERATOR>` prints the syncs of every client of that operator,
newest first: the time, the client ID, the status, the IP address, the platform,
the version, and the installed content. `admin syncs --client <CLIENT-ID>`
reads one client. `--limit` sets the number of rows, from 1 to 1000 and 50 by
default, and `--json` prints the rows as JSON.

### Diagnose why a client sends no note

A client that syncs and sends no note looks healthy from the server. The causes
are on the machine: the program is too old, `link` never connected Claude,
every note broke a rule, or no note was written. `admin diagnose` shows which
one, from the admin's machine:

```bash
brainmaker admin diagnose example
brainmaker admin diagnose --client brainmaker-sync-example --limit 100
```

It prints, for every client of the operator, what the server saw of it, the
state that the client last reported, and the newest lines of its run log:

```text
example  brainmaker-sync-example
  server    last sync 2026-10-05T10:00:03+02:00  version 0.1.10  notes stored 0
  report    received 2026-10-05T10:00:04+02:00  read on the client at 2026-10-05T10:00:02+02:00
  software  0.1.10  darwin-arm64
  content   a377aa94  installed 2026-10-01T09:00:00+02:00  present
  link      hook present  block present  skills 12  agent present
  outbox    waiting 0  rejected 4  sent 0  ignored 0  last push -  operator named
  finding   4 note(s) broke a rule on that machine and moved to rejected/, and none was sent. The run log names the rule: frontmatter (1), kind (3).
  log       2026-10-05T10:00:02+02:00  sync  push.rejected  rule kind  count 3
  log       2026-10-05T10:00:02+02:00  sync  push.rejected  rule frontmatter  count 1
  log       2026-10-05T10:00:02+02:00  sync  content.up_to_date  a377aa94
```

A line that starts with `finding` names a cause. `--limit` sets how many lines
of the run log print for each client, 20 by default, while the findings always
read up to 1000 lines from the server; `--json` prints everything as JSON. A
client that last synced more than 7 days before the server's answer gets a
finding first, saying that everything below can be old; when the server also
holds no report, the finding says that the server deletes a report 30 days
after it came and to run `sync` on that machine. A client older than the
diagnostic report sends none: the command then says so, with the version that
the client named at its last sync. The command asks no client for anything.
Each client sends its report itself, and the command reads what the server
stored.

Findings for an absent hook and for a client that never wrote a note end with
what to check for an operator who works in Cowork: the project must link the
folder `~/.brainmaker`, the project's instructions must tell Claude to read the
content briefing and write the end-of-session note in `outbox/`, and the
operator must start the work in that project.

For a retired client with a removal order, a line that starts with `removal`
says where the removal stands, and the finding below it says what to do. See
[Retire a person's clients](#retire-a-persons-clients).

### What the diagnostic report holds

`sync`, `push`, `self-update`, `link`, and `unlink` write one line for each
thing that they did into `~/.brainmaker/diagnostics.jsonl`, the run log. After
the outbox steps, `sync` sends a report to the server: the new lines of the run
log, and the state of the machine. It sends one at most once in 30 minutes. A
`link` or an `unlink` that worked cuts that wait to 90 seconds, so the report
soon says what the command changed.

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

Every value is a word from a fixed list, a bounded number, a content hash, or a
version. No field holds free text. The report therefore never holds the client
identifier, the client secret, a token, a URL, a path, the name or the text of a
note, the reason beside a rejected note, or an error message. A failure is
named by a word such as `unreachable`, and a rejected note by the rule that it
broke, such as `kind`. The report says nothing of a Cowork project.

The server never asks for a report, and nothing in its answer changes what
`brainmaker` does. Only the admin reads the reports: no route gives a client a
report back. A report that fails prints nothing and changes no exit code, and
its lines go with the next one. The run log stays under 256 KiB: past that size
it is cut to its newest 128 KiB.

### Retire a person's clients

When a person leaves the team, the content must not stay on their machine.
Revoking the client is not enough: `sync` then keeps the installed content, and
Claude keeps reading it. One command on the admin's machine removes it:

```bash
brainmaker admin retire example
```

The command shows each client of that person, and asks before it does anything:

```text
This takes brainmaker off the machine of each client below:

  - brainmaker-sync-example  example  last sync 2026-10-06T12:05:00+02:00  version 0.1.10  darwin-arm64

The server retires each client, and gives it no content from now on. At its next
sync, each client removes the content, the sealed settings, the program copy, and
what link wrote into ~/.claude.
The outbox on that machine stays, with every note in it.
This has no way back: a client that received an order is never restored, and a
person who comes back gets a new client.

Retire 1 client(s)? [y/N]
```

On `y`, it signs one removal order for each client, with the removal key at
`~/.brainmaker/removal-signing.key`, and stores it on the server with the
admin's own credential. The server retires each client, and from then on it
gives that client no content.

| To | Add |
|---|---|
| Take the outbox away too, with every note in it, sent or not | `--remove-outbox` |
| Retire one client by its ID, registered or not | `--client <CLIENT-ID>` in place of the operator |
| Sign with a key at another path | `--key <PATH>` |
| Skip the question, in a script | `--yes` |

A client that already holds a removal order gets no second one, and the command
prints whether its stored order keeps or removes the outbox. When you pass
`--remove-outbox` and a selected client already holds an order that keeps the
outbox, the command stores orders for the other selected clients first and then
exits 1 naming the client whose outbox stays.

After it stores the orders, the command names each client that runs a version
older than 0.1.10, says that it keeps its content until it updates and obeys at
the first sync after that, and prints `Each client removes brainmaker at its
next sync. Read where each removal stands with admin diagnose.` when at least
one client is current. When every client is too old, it prints only `Read
where each removal stands with admin diagnose.`.

Then wait for the removal, and revoke the client at the issuer after it. The
retirement order is three steps: retire the clients, wait until
`admin diagnose` shows the removal report, and only then revoke them at the
issuer.

```bash
brainmaker admin diagnose example
```

```text
example  brainmaker-sync-example  retired
  server    last sync 2026-10-06T12:05:00+02:00  version 0.1.10  notes stored 14
  removal   ordered 2026-10-06T12:00:00+02:00  outbox keep  served 2026-10-06T12:05:00+02:00  reported removed 2026-10-06T12:05:01+02:00  root kept  notes unsent 1
  finding   The registry marks this client as retired, so the server refuses its notes.
  finding   brainmaker removed itself from that machine: the client reported it at 2026-10-06T12:05:01+02:00. Its root directory stays, with what brainmaker did not remove: the outbox when the order keeps it, a file that brainmaker did not write, or on Windows the program that ran. 1 note(s) that were never sent stay in its outbox.
```

Revoke only after `reported removed`. A client that the issuer refuses asks
the server for nothing, so it never receives the order, and its content stays.
On a Mac, even after `reported failed`, the hourly agent tries again while the
program copy is still there, so do not revoke the client before it reports
`removed`.

On that machine, the next `sync` receives the order: at the next Claude
session, or within the hour on a Mac with the hourly agent. It removes what
`uninstall` removes, with no question, and prints what it did, even with
`--quiet`:

```text
The administrator of this brainmaker ordered its removal from this machine.
brainmaker is removed from this machine.
The directory /Users/you/.brainmaker stays, with what brainmaker did not remove.
1 note(s) that were never sent stay in /Users/you/.brainmaker/outbox.
```

What to know before you rely on it:

- A client obeys only an order that a key in `REMOVAL_KEYS` of its own build
  signed, and only an order that names that client. A build with no removal key
  obeys none, and `admin retire` then stops before it stores anything.
- Check the list before you answer `y`. A client that the server retired with
  an order is never restored, and its machine removes brainmaker within the hour
  on a Mac.
- A client older than the first version with removal orders does not know them.
  It gets no new content, keeps what it has, and obeys after it updates. On
  Windows and Linux nothing updates it but a person who runs `self-update`.
- The order has no end date. It removes every later install that carries the
  same credential. So a client ID that received an order is spent: the server
  never restores it, and a person who comes back gets a new client.
- The order removes what brainmaker wrote, where brainmaker wrote it. A copy of
  the content that a person made elsewhere stays, and so does the program file
  that they downloaded.
- A machine that never starts a Claude session, and has no hourly agent, never
  asks the server and never receives the order.
