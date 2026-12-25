+++
title = "brainmaker(1)"
kind = "man"
section = 1
aliases = ["brainmaker", "sync", "outbox", "admin-cli", "removal-order"]
verified = 2026-12-25
related = ["../INDEX.md", "../guide.md", "../releasing.md", "../server-api.md", "../security.md", "brainmaker.env.md", "brainmaker-sign.md"]
+++

# brainmaker(1)

## NAME

brainmaker - keep local content, notes, updates, and diagnostics in step with the server

## SYNOPSIS

`brainmaker [COMMAND] [OPTIONS]`

`brainmaker status [--json [--endpoints]] [OPTIONS]`

`brainmaker admin pull-outbox <DIR> [OPTIONS]`

`brainmaker admin status [--json] [OPTIONS]`

`brainmaker admin syncs <OPERATOR> [--limit N] [--json] [OPTIONS]`

`brainmaker admin syncs --client <CLIENT-ID> [--limit N] [--json] [OPTIONS]`

`brainmaker admin diagnose <OPERATOR> [--limit N] [--json] [OPTIONS]`

`brainmaker admin diagnose --client <CLIENT-ID> [--limit N] [--json] [OPTIONS]`

`brainmaker admin retire <OPERATOR> [--remove-outbox] [--key PATH] [--yes] [OPTIONS]`

`brainmaker admin retire --client <CLIENT-ID> [--remove-outbox] [--key PATH] [--yes] [OPTIONS]`

`brainmaker -h | --help`

`brainmaker admin -h | --help`

`brainmaker -V | --version`

## DESCRIPTION

`brainmaker` is a single binary that keeps the shared content under `~/.brainmaker/content` in step with an HTTP API, replaces itself with a newer signed build, sends the operator's outbox notes to the server, reports bounded diagnostics, and obeys a signed removal order. It runs once per invocation and exits; it is not a content editor and not a sync daemon. The binary carries no endpoint and no credential. Both arrive in a provisioning file that is read once and sealed under the root. The default root is `~/.brainmaker`; `--dir` names another root and is made absolute before any path is stored or written.

The root holds the content, the sealed settings, the state file, the outbox, the run log, and the program copy that the Claude hook runs. `brainmaker link` bridges the synced content into `~/.claude`, `brainmaker admin` reads the fleet and collects notes, and `brainmaker uninstall` removes what brainmaker wrote while keeping the outbox. [brainmaker.env(5)](brainmaker.env.md) describes the provisioning file format in full.

### Commands

| Command | Effect | Writes |
|---|---|---|
| `sync` | Update the content when the server has a newer version. The default when no command is given. When the content step updated the content or found it current, and the `SessionStart` hook of this root is in `~/.claude/settings.json`, link each new skill and remove each link into the content whose skill the content no longer ships. Then ask the server for the operator name, send the notes in the outbox, and send the diagnostic report when one is due. When the server answers with a removal order for this client, remove brainmaker from this machine instead. | `content/`, `state.json`, `~/.claude/skills`, `operator`, `outbox/`, `push.json`, `diagnostics.json` |
| `status` | Print the installed hash, the latest hash, both software versions, the operator, and the notes in the outbox. With `--json`, print one JSON document. It changes nothing. | nothing |
| `push` | Send the notes in the outbox now. | `outbox/`, `push.json` |
| `admin pull-outbox <DIR>` | Write each note that waits on the server into `DIR`, and mark it as collected. | files in `DIR` |
| `admin status` | Print the fleet: one line per operator, then one per client that no operator holds. | nothing |
| `admin syncs <OPERATOR>` | Print the syncs of every client of `OPERATOR`, newest first. | nothing |
| `admin syncs --client <CLIENT-ID>` | Print the syncs of one client, newest first. | nothing |
| `admin diagnose <OPERATOR>` | Print, for every client of `OPERATOR`, what the server saw of it, the state that it last reported, why no note arrives, and the newest lines of its run log. | nothing |
| `admin diagnose --client <CLIENT-ID>` | Print the same for one client. | nothing |
| `admin retire <OPERATOR>` | Take brainmaker off the machines of a person who left: sign one removal order for each client of `OPERATOR`, and store it on the server. It asks first. | nothing on this machine |
| `admin retire --client <CLIENT-ID>` | The same for one client. | nothing on this machine |
| `self-update` | Replace this binary with the newest build for this platform. | the binary |
| `link` | Bridge the synced content into `~/.claude`, and create the outbox. On macOS, also install and load the hourly LaunchAgent. For the admin's credential, write the LaunchAgent alone, and remove the rest. | `~/.claude/skills`, `settings.json`, `CLAUDE.md`, `~/Library/LaunchAgents/it.damac.brainmaker.plist`, `outbox/` |
| `unlink` | Remove what `link` wrote, and nothing else. | the same four |
| `uninstall` | Remove what `link` wrote, then what brainmaker wrote under the root, then the root when it is empty. It asks first. | the same four, and the root |
| `session-context` | Print the `SessionStart` JSON the linked hook returns. | nothing |

The parser accepts one command. A second command is an error, and so is any unrecognized argument. `admin` takes one subcommand: `pull-outbox`, `status`, `syncs`, `diagnose`, or `retire`. `pull-outbox`, `syncs`, `diagnose`, and `retire` take one value after the subcommand. `brainmaker admin --help` prints the admin help.

`sync`, `push`, `self-update`, `link`, and `unlink` append one line for each thing they did to the run log, `diagnostics.jsonl`. Every admin command asks the issuer for a token with the scope `outbox:read`; an issuer that does not grant it fails the command with `this credential cannot read the outbox`. Admin commands print the client IDs that the server reports and never print the credential of the machine they run on. The admin installs from a package into `~/.brainmaker` like everyone else; `link` sees a credential that reads the outbox and sends no notes, and connects nothing to Claude. A credential that holds both `sync` and `outbox:read` lets its Claude read the content as instructions and read every note, and `admin pull-outbox` marks each collected note, so a second admin who runs it takes notes away from the first.

### Provisioning and settings

Every command except `uninstall` loads settings. If no sealed store exists, the run searches for a provisioning file once, validates it, seals it at `~/.brainmaker/confidential/config.enc`, and removes the file unless `--keep-config` is given. `--keep-config` leaves the file in place and logs a warning on every run because it still holds the client secret. A provisioning file that fails validation leaves the previous store and the file untouched. After the store exists, the run reads the sealed settings unless an explicit provisioning file is found in the search order. The environment overrides the stored value for each key, and `--url` overrides the base URL above the environment. When no source supplies a base URL, the command exits 1 and asks for a provisioning file. `uninstall` loads no settings and never imports a provisioning file. See [brainmaker.env(5)](brainmaker.env.md).

### Content sync and self-update

`sync` is the default command. It reads the latest content hash route, compares it with `state.json`, and downloads and extracts the signed archive only when the server offers another hash. The content release must be signed by a key in `CONTENT_KEYS` and the archive's SHA-256 and size must match the signed payload before extraction. A release with another hash whose sequence is not higher than the installed one is refused and exits 1; `--force` installs it. Extraction goes through `.staging` and `.trash`, rejects escaping paths and symbolic links, caps one entry at 256 MiB, the total payload at 1024 MiB, and the archive at 512 MiB. One run holds `.lock` while installing content and waits up to 30 seconds for another run. A failed content step does not stop the outbox steps: they run first, and the content error is then returned.

After a content step that installed a release or found the installed content current, `sync` brings the skill links into line with the content before the outbox steps. It removes each link under `~/.claude/skills` that points into the content directory and whose skill the content no longer ships, then links each shipped skill that has no link yet. A user's own skill directory and a link to a place outside the content directory stay untouched. The step runs only when the `SessionStart` hook of this root is in `~/.claude/settings.json`; the administrator's machine has no hook and gets no link. `sync` never writes `settings.json` or `CLAUDE.md`.

`sync` holds `.lock` while it refreshes the skill links. When another run holds the lock, `sync` skips the step without waiting, because that run swaps the content and refreshes the links itself. The step does not run after a content step that failed, was `Busy`, or was `Unreachable`. For each link it adds or removes, `sync` prints `Linked the skill <name>.` or `Unlinked the skill <name>.`; it prints nothing when there is no change, and `--quiet` hides those lines. A failure prints `notice: cannot link the skills: ...`, which `--quiet` also hides, and never changes the exit code. The step writes no run-log event and adds no field to the diagnostic report.

After the content step and the skill step, `sync` asks the server for the operator name, sends notes in the outbox, and sends the diagnostic report when one is due, unless the server answered with a removal order. A content step that updated or failed still runs the outbox steps; their failures are notices and never change the content result. After a content step that did not fail, `sync` also checks the software manifest. When a newer build is published, it prints one line, which `--quiet` hides; it writes nothing about it to the run log and never installs the build. `--no-update-check` skips that check.

`self-update` reads the signed software manifest, checks it against `PUBLIC_KEYS`, compares versions, downloads the build for this platform, verifies its SHA-256 against the signed manifest, and replaces the running binary after checking its exact `--version` line. It also replaces the copy under `<root>/bin/brainmaker` when that is another file, so the Claude hook does not stay on the old version. A run that finds itself current replaces an older or damaged copy there too, when the running binary is the published build; it creates no copy where none exists. `--check` reports a newer version and installs nothing; `--force` reinstalls the same version. Release notes, the five platform keys, and signing key rotation are covered in [the release guide](../releasing.md).

### LaunchAgent

`link` writes `it.damac.brainmaker.plist` on macOS only, at `~/Library/LaunchAgents/it.damac.brainmaker.plist` unless `--agent-dir <PATH>` names another directory. The agent runs this through `/bin/sh -c` at minute 0 of every hour, and once at each login:

```sh
date; "<root>/bin/brainmaker" --dir "<root>" self-update --quiet; "<root>/bin/brainmaker" --dir "<root>" sync --quiet --no-update-check
```

`sync` runs even when `self-update` fails. Both write to `<root>/agent.log`, so the log holds one date line per run and the errors, if any. At the start of every `sync`, brainmaker cuts the log in place when it is over 1 MiB (1,048,576 bytes), leaving at most the last 256 KiB (262,144 bytes) from the start of a line; a failed cut changes nothing and prints nothing. The admin's agent runs `date` and `self-update --quiet` only. The agent uses the program copy under the root, the same file the Claude hook runs. `link` loads the agent with `launchctl bootstrap` for the account that owns the property list; a `launchctl` failure prints a notice and does not fail `link`, because launchd loads the file at the next login. An unchanged property list is neither rewritten nor reloaded. `unlink` and `uninstall` run `launchctl bootout` and remove the file. With `--claude-dir` and no `--agent-dir`, `link`, `unlink`, and `uninstall` leave the agent alone, because a link into another Claude directory, such as the installer's dry run, must not start an hourly job against its root. `--agent-dir` writes the property list to that directory and does not load it. On Windows and Linux there is no agent.

### Link and unlink

`link` requires the content directory unless the credential is the admin's. For an operator credential, or a run with no credential, it writes five things: one symbolic link per shipped skill under `~/.claude/skills` (a skill is a directory under `content/.claude/skills` that holds `SKILL.md`); a copy of the running binary at `<root>/bin/brainmaker`; two `SessionStart` hook entries in `~/.claude/settings.json`; a marked block in `~/.claude/CLAUDE.md` naming the content directory; and the outbox directory `<root>/outbox/` with mode 0700. It also removes any link into the content directory whose skill the content no longer ships. The two hook commands are `"<root>/bin/brainmaker" --dir "<root>" sync --quiet --no-update-check # brainmaker-link` with timeout 60 and `"<root>/bin/brainmaker" --dir "<root>" session-context # brainmaker-link` with timeout 15. `link` writes both commands into one `SessionStart` group. Claude Code starts the matching hooks of an event in parallel, with no promised order inside the group ([hooks documentation](https://code.claude.com/docs/en/hooks.md), section "Hook handler fields"). Each path in the command is one double-quoted shell word with a backslash before `$`, the backtick, `"`, and `\`; a path holding a control character fails `link`. The `CLAUDE.md` block opens with `<!-- brainmaker-link: start -->` and closes with `<!-- brainmaker-link: end -->`. The hook does not install the binary and installs only the `SessionStart` path, not the content's other hooks, which are written for the vault as a project.

`link` and `unlink` are idempotent and never touch a file they did not write. A skill name that already exists as a real directory is reported and skipped; a symbolic link to another target is reported and skipped; a link pointing at an older layout under the content directory is replaced. `unlink` removes only skill links into the content directory, only hook entries whose command ends with `# brainmaker-link`, the marked `CLAUDE.md` block, and the LaunchAgent; it leaves other skill links, other hooks, and other `CLAUDE.md` text alone. `link` and `unlink` replace `settings.json` and `CLAUDE.md` through a temporary file and a rename, so a run that stops part-way leaves the old file whole. A symbolic link stays a link and an existing file keeps its mode. They exit 1 and leave the file as it is when it exists but cannot be read as text, and when `CLAUDE.md` holds a marker pair that is not one start marker followed by one end marker; the error names the file and the count of each marker.

Before it writes anything, `link` asks the issuer for an `outbox:read` token and, when it gets one, for an `outbox:write` token. A credential that gets the first and not the second is the admin's. For it, `link` prints `This credential collects the notes and sends none, so link connects nothing to Claude.`, removes any skill link, hook entry, or block that an earlier run wrote, copies the program, writes the LaunchAgent with `self-update` alone, and prints the `admin pull-outbox` command `Collect the notes with: <prefix> admin pull-outbox <DIR>`. It creates no outbox and needs no content directory. Every other credential, and a run with no credential, gets the bridge. When a token request fails for a reason other than `invalid_scope`, `link` exits 1 with `cannot learn from the issuer which role this credential holds, so link changed nothing`.

### Session-context output

`session-context` prints one JSON object on standard output, in the shape a Claude `SessionStart` hook returns:

```json
{
  "hookSpecificOutput": {
    "hookEventName": "SessionStart",
    "additionalContext": "# Shared content, synced by brainmaker\n\n..."
  }
}
```

Claude Code caps the `additionalContext` string of a hook at 10,000 characters ([hooks documentation](https://code.claude.com/docs/en/hooks.md), section "JSON output"), saves a longer one to a file, and gives the model only the path and a preview of at most 2,000 characters. `session-context` therefore keeps the whole string, notices included, within 10,000 bytes; a count in bytes is never below a count in characters.

The context opens with a header that names the content directory, then `The outbox` section, then these files from the content directory, in this order. Except in the long-path case below, the header and `The outbox` section stand in full before the files. The files share the room that is left, in order, so the briefing goes first, and no file has a cap of its own. A missing or empty file is skipped. A file that does not fit is cut at a line end, and a notice gives the line numbers and the full path and tells Claude to read the rest before any other work. A file with no room for one line becomes one line with its full path and the same instruction. The context therefore names every file that is there and is not empty.

1. `CLAUDE.md`
2. `wiki/hot.md`
3. `agent-memory/OPEN-THREADS.md`
4. `agent-memory/PREFERENCES.md`

When the path of the installation is so long, roughly 1,000 bytes or more, that the full paths of the files do not fit, a notice replaces the files. It tells Claude to tell the operator and names the files by their path in the content directory. The notice stands in each case; the outbox section goes as a whole when all three do not fit, and the header goes when the two that are left do not fit.

`The outbox` section comes from local files only. It opens with the path of the outbox, stated once, where Claude writes the end-of-session note, and gives the operator name in `operator`, or says that the server named none. It gives the count of notes that wait and the count of notes that were rejected. It always holds the format of a note: its name, its frontmatter, the four words that `kind` takes (`fact`, `decision`, `anomaly`, and `question`), `domain`, and an example.

When the `rejected` directory of the outbox holds notes, a part before the format of a note counts them, names at most 5, newest first by modification time, each with the rule it breaks, and counts the others. It tells Claude to tell the operator first, write a corrected copy into the outbox under a valid name that no file there has, and only then remove the rejected note and its `.reason.txt`. Claude asks the operator before it removes an empty note, and does not open or copy a symbolic link. With no rejected note, the part is absent.

The rule comes from a new check of the note, not from its `.reason.txt`. No text of a reason file or of a note enters the context, and a missing or damaged reason file changes nothing. The context shows a note's name only when the name is at most 120 bytes of ASCII letters, digits, `-`, `_`, and `.`; any other name is only counted. A note that passes every check on this machine is described as one that the server probably refused.

Before it reads any file, `session-context` looks for up to 500 ms for a `sync` that holds the shared lock on `<root>/.session.lock`. When it sees one, it goes on as soon as no `sync` holds the lock. It waits at most 10 seconds in total, because the hook entry stops the command after 15 seconds. When that limit passes, or when the lock file cannot be opened, it reads the files that are there. The wait never makes it fail, and it creates neither the root directory nor the lock file. With no `sync` running, the command takes 500 ms longer.

With no content, or with every file empty, the command prints `{}` and the session is unchanged. The command always prints, even under `--quiet`, because the hook reads its standard output. `link` registers the command; it is not meant to be run by hand.

### Uninstall removal

`uninstall` loads no settings, so it runs where the sealed store no longer opens, and it never imports a provisioning file. With `uninstall`, the parser rejects `--config`, `--keep-config`, and `--url` with `<flag> has no effect with uninstall, which loads no settings`, and the run exits 1. It asks `Remove brainmaker? [y/N]` before removing anything; only `y` or `yes`, in any case, goes on. It works in this order:

| Step | Removes | When |
|---|---|---|
| 1 | The LaunchAgent, the skill links, the `SessionStart` hook, and the `CLAUDE.md` block that `link` wrote, as `unlink` removes them | the root is recognized or does not exist |
| 2 | `content/`, `.staging/`, `.trash/`, `.download.zip`, `.lock`, `.session.lock`, `.update.lock`, `.outbox.lock`, `.admin.lock`, `.diagnostics.lock`, `agent.log`, `operator.tmp`, `operator`, `push.json.tmp`, `push.json`, `diagnostics.jsonl.tmp`, `diagnostics.jsonl`, `diagnostics.json.tmp`, and `diagnostics.json` | the root is recognized |
| 3 | `bin/brainmaker`, and every `bin/.brainmaker*` file that `link` or `self-update` left | the root is recognized |
| 4 | `state.json.tmp`, `state.json`, `confidential/config.tmp`, and `confidential/config.enc` | the root is recognized |
| 5 | `bin/`, `confidential/`, and then the root | each one is empty |

The root is recognized when it holds a `state.json` of the shape that `sync` writes, or a `confidential/config.enc` that starts with the sealed header. When the root exists but is not recognized, the run changes nothing, step 1 included, and says so. The agent, the hook, and the `CLAUDE.md` block are not checked against their root, so step 1 under a wrong `--dir` would cut off a real install elsewhere. Step 4 comes last because those two files are the marks: a run that stops part-way keeps them, and the next run still recognizes the root. A file that cannot be removed before the marks stops the run and leaves the marks for the next run. That includes step 1: a damaged block in `CLAUDE.md` stops the run before step 2, so repair the file and run the command again. Only a [removal order](#removal-order) goes past it.

`outbox/` stays in every case, with every note in it, sent or not. The run prints how many notes were never sent: those that wait in `outbox/` and those in `outbox/rejected/`. The root then stays too, because it holds `outbox/`.

A root that still holds other entries after step 5 stays, and the run names them. A symbolic link goes without the target that it names. That includes the root: when it is a link, step 5 removes the link, and the directory it names stays, empty. The program that runs `uninstall` stays, unless it is `bin/brainmaker`, and the run prints its path. Windows cannot remove a running program, so there the run prints a notice and the path to delete after the command exits. The sealed settings hold the client credentials; a new install needs a new provisioning file from the administrator, and the old credentials stay valid on the server until the administrator revokes them. Restart any open Claude session after uninstall, because it keeps the hook it loaded when it started.

### Status output

`status` prints one `key value` pair per line:

| Key | Value |
|---|---|
| `root` | The root directory |
| `content` | The content directory |
| `store` | Path of `config.enc` |
| `settings` | `imported from <path> (the file was removed)`, `imported from <path> (the file is still there)`, `read from the sealed store`, or `read from the environment` |
| `api base` | The base URL in use |
| `token url` | The token endpoint in use, or `<none>` |
| `auth` | `absent`, or `client-credentials grant, scope sync, outbox:write for the outbox, and outbox:read for the admin commands, client id N characters, secret N characters`. Never a credential itself. |
| `key` | `release` or `development`, naming which build key this binary carries |
| `binding` | What ties the sealed store to this machine: `machine identifier`, `home directory path (weak)`, or `none (weak)`. A `(weak)` value means a copy of `config.enc` opens on another machine. |
| `signing` | The three key counts, as `N trusted software key(s), N trusted content key(s), N trusted removal key(s)`. `0` software keys means it installs no update; `0` content keys means it installs no content; `0` removal keys means it obeys no removal order. |
| `installed` | The hash in `state.json`, or `<none>` |
| `present` | `yes` when `content/` is a directory, else `no` |
| `latest` | The hash the server reports, `<unknown>` when it cannot be reached, or `<none>` when it answers with a removal order |
| `state` | `up to date`, `stale`, `not installed`, or `cannot check: <reason>`. With a removal order that this client trusts: `the administrator ordered the removal of brainmaker; the next sync removes it from this machine`. `status` itself removes nothing. |
| `software` | This binary's version |
| `platform` | This machine's manifest key, for example `darwin-arm64` |
| `published` | The manifest version, or `<unknown>` |
| `update` | `none`, `available; run <path of this binary> self-update`, `not built for this platform; the manifest offers <platforms>`, or `cannot check: <reason>` |
| `operator` | The name in `operator`, which the last `sync` wrote, or `<none>` |
| `outbox` | `N waiting, N rejected`, counted from the files |
| `pushed` | The age of the last push that sent a note, in its largest whole unit, such as `2 days ago`, or `<none>` |
| `reported` | The age of the last diagnostic report that the server stored, in the same form, or `<none>` |

The last four rows read local files only. `status` changes nothing, including when the server cannot be reached; it reports that state and exits 0.

### Status JSON

`status --json` prints the same facts as one JSON document on one line of standard output, and every other line goes to standard error. `--quiet` does not hide the document. The command exits 0 whenever it prints the document, also when a check failed, so a script reads the fields and not the exit code. When the settings do not load, standard output stays empty, `error: <reason>` goes to standard error, and the exit code is 1.

This section is the contract of the document. A time is a number of seconds since the Unix epoch. A value that does not exist is `null`, and a field is left out only where the table says so. The order of the fields is not part of the contract.

| Field | Type | Value |
|---|---|---|
| `schema` | integer | `1`, the number of this contract |
| `generated_at_unix` | integer | When `status` read the clock, before it asked the server |
| `root` | string | The root directory |
| `content_dir` | string | The content directory |
| `store_path` | string | Path of `config.enc` |
| `settings.source` | word | Where the settings of this run came from |
| `settings.imported_from` | string | The provisioning file. Left out unless `settings.source` is `imported` |
| `settings.import_file_removed` | boolean | Whether the import removed that file. Left out unless `settings.source` is `imported` |
| `api_base` | string | The base URL in use. Left out without `--endpoints` |
| `token_url` | string | The token endpoint in use, or `null` when no credential is set. Left out without `--endpoints` |
| `auth.kind` | word | Whether a credential is set |
| `key_class` | word | Which build key this binary carries |
| `binding.kind` | word | What ties the sealed store to this machine |
| `binding.weak` | boolean | `true` when a copy of `config.enc` opens on another machine |
| `signing.software_keys` | integer | The number of trusted software keys |
| `signing.content_keys` | integer | The number of trusted content keys |
| `signing.removal_keys` | integer | The number of trusted removal keys |
| `content.installed_hash` | string | The hash in `state.json`, or `null` when nothing is installed or the file is missing or damaged |
| `content.installed_at_unix` | integer | When that release was installed, or `null` |
| `content.sequence` | integer | The sequence of the installed release, or `null` when `state.json` holds none |
| `content.present` | boolean | `true` when `content/` is a directory |
| `content.latest_hash` | string | The hash of the release that the server offers, or `null` when it gives no usable release |
| `content.latest_sequence` | integer | The sequence of that release, or `null` when it has none |
| `content.state` | word | How the installed content compares with that release |
| `content.state_reason` | string | Why the content check failed, or `null` when it did not. Left out without `--endpoints` |
| `software.version` | string | This binary's version |
| `software.platform` | string | This machine's manifest key, for example `darwin-arm64` |
| `software.published_version` | string | The manifest version, or `null` when the manifest is not usable |
| `software.update` | word | Whether a newer build exists |
| `software.update_reason` | string | Why the software check failed, or `null` when it did not. Left out without `--endpoints` |
| `outbox.operator_named` | boolean | `true` when the last `sync` wrote a name into `operator`. The document never holds the name |
| `outbox.waiting` | integer | The notes that wait in `outbox/` |
| `outbox.rejected` | integer | The notes in `outbox/rejected/` |
| `outbox.last_push_at_unix` | integer | The last push that sent a note, or `null` |
| `outbox.last_report_at_unix` | integer | The last diagnostic report that the server stored, or `null` |

Each word field takes one word of a fixed list:

| Field | Word | Meaning |
|---|---|---|
| `settings.source` | `imported` | This run imported a provisioning file |
| | `sealed_store` | The sealed store held the settings |
| | `environment` | The environment or `--url` supplied the settings, and no store was needed |
| `auth.kind` | `absent` | No credential is set |
| | `client_credentials` | The client-credentials grant is set |
| `key_class` | `release` | The binary carries the release key |
| | `development` | The binary carries the published development key |
| `binding.kind` | `machine_identifier` | The store is bound to the identifier of this machine |
| | `home_directory_path` | The store is bound to the path of the home directory, which is weak |
| | `none` | The store is bound to nothing, which is weak |
| `content.state` | `up_to_date` | The two hashes match, and `content/` is a directory |
| | `stale` | The server offers another release, which the next `sync` installs, or the two hashes match and `content/` is missing |
| | `not_installed` | No hash is installed |
| | `cannot_check` | The server gave no release that a trusted key signed. The cause can be the network, an HTTP status, or a failed signature |
| | `not_newer` | The server offers another release whose sequence is missing or not higher than the installed one, so `sync` refuses it. The text row prints `stale` |
| | `removal_ordered` | The server answered with a removal order that this client trusts, and the next `sync` removes brainmaker |
| `software.update` | `none` | No newer build is published |
| | `available` | A newer build exists for this platform |
| | `not_built_for_platform` | A newer version exists, and the manifest has no build for this platform |
| | `cannot_check` | The manifest cannot be read, or it fails its signature check |

Four promises hold for every release:

1. Within one `schema` number, no field is renamed or removed.
2. A release can add a field, so a reader ignores a field that it does not know.
3. A word keeps its meaning. A release can add a word, so a reader treats a word that it does not know as unknown.
4. A change that breaks a promise gets a new `schema` number and a new value of the option, such as `--json=2`. Plain `--json` stays schema 1.

The document holds no credential, no length of one, and no name of the operator. `--endpoints` adds the two URLs and the two reasons, because the text of a failed request names the URL. Leave the option out when the document goes to another person or system.

A machine that is current prints this document, shown here with line breaks:

```json
{
  "schema": 1,
  "generated_at_unix": 1790683200,
  "root": "/Users/you/.brainmaker",
  "content_dir": "/Users/you/.brainmaker/content",
  "store_path": "/Users/you/.brainmaker/confidential/config.enc",
  "settings": {"source": "sealed_store"},
  "auth": {"kind": "client_credentials"},
  "key_class": "release",
  "binding": {"kind": "machine_identifier", "weak": false},
  "signing": {"software_keys": 1, "content_keys": 1, "removal_keys": 1},
  "content": {
    "installed_hash": "a1b2c3d4",
    "installed_at_unix": 1790500000,
    "sequence": 1790498500,
    "present": true,
    "latest_hash": "a1b2c3d4",
    "latest_sequence": 1790498500,
    "state": "up_to_date"
  },
  "software": {
    "version": "0.1.6",
    "platform": "darwin-arm64",
    "published_version": "0.1.6",
    "update": "none"
  },
  "outbox": {
    "operator_named": true,
    "waiting": 2,
    "rejected": 1,
    "last_push_at_unix": 1790510400,
    "last_report_at_unix": 1790681400
  }
}
```

### Outbox

The operator's Claude writes one note per session into `<root>/outbox/`, as `YYYY-MM-DD-<slug>.md`. `sync` and `push` send the notes, oldest first, under the lock `<root>/.outbox.lock`. A run that finds the lock held sends nothing. `push` asks the issuer for a token with the scope `outbox:write` only when a note is ready. A credential whose issuer client may hold `sync outbox:write outbox:read` has both roles; give both only to a person who needs both, because that person's Claude can then read every note.

| Check, in order | A file that fails it |
|---|---|
| The name does not start with `.`, ends with `.md`, and the entry is not a directory | Is ignored |
| The entry is a regular file, and not a symbolic link | Moves to `rejected/` |
| The file has not changed for 60 seconds, and does not change while it is read | Waits for the next run |
| The name matches `^[0-9]{4}-[0-9]{2}-[0-9]{2}-[a-z0-9][a-z0-9-]{0,99}\.md$` | Moves to `rejected/` |
| The file is 1 byte to 64 KiB, valid UTF-8, with no NUL and no byte-order mark | Moves to `rejected/` |
| The frontmatter passes the rules below | Moves to `rejected/` |

The frontmatter starts with `---` and a line end, LF or CRLF, and ends at the next line that is exactly `---`. A key line is `key: value` at column 0; indented lines, list items, blank lines, and `#` comments carry nothing; any other line fails. A line of the frontmatter may not hold a line break other than LF or CRLF, such as a lone carriage return, a next-line character, a line separator, or a paragraph separator, because a YAML reader could find a second key behind it. A value is trimmed; a quoted value ends at its closing quote, and an unquoted value ends before ` #`. `kind` is required and is `fact`, `decision`, `anomaly`, or `question`. `domain` is required and matches `^[a-z0-9][a-z0-9-]{0,31}$`. No top-level key appears twice, `author` and `review_flags` included. The server applies the same rules, but it can still hold a note from a client older than the line-break rule. The name on the note comes from the server, from the credential that sent it, and never from the note: an `author` line is kept only as a claim.

A file that moves to `rejected/` gets `<name>.reason.txt` beside it, with the rule it broke or the reason the server gave. A name that is taken in `rejected/`, or under `sent/`, gets `-2`, `-3`, and so on before `.md`.

When no note is ready, the run makes no request. Otherwise it asks for an `outbox:write` token and sends each note to `POST {base}/{outbox route}/<name>`:

| Answer | The note |
|---|---|
| `201`, `200` | Moves to `sent/<YYYY-MM>/`, where `YYYY-MM` is the first 7 characters of the `received_at` that the server returned |
| `201`, `200` without a `received_at` that starts with `YYYY-MM` | Stays, because nothing proves that the server holds it. The run prints a notice and stops. |
| `400`, `413` | Moves to `rejected/`, with the server's reason |
| `401`, `403`, `404`, `429`, `5xx`, a redirect, another status, or no answer | Stays. The run prints a notice and stops. |
| `invalid_scope` from the token endpoint | Every note stays. The run prints a notice and stops. |

The server answers a note it already holds as a duplicate, so a run that was stopped half way loses nothing. A note that changed on disk while it was sent is not moved to `sent/` or `rejected/`; it stays in `outbox/` and waits for the next run. If one file cannot be moved out of `outbox/`, the run reports that error and goes on with the remaining notes. A run that sent at least one note writes `<root>/push.json` through a temporary file and a rename:

```json
{ "last_push_at_unix": 1790500000, "last_push_notes": 2 }
```

A failed push in `sync` prints one `notice:` line to stderr, which `--quiet` hides, and never changes the exit code of `sync`. `push` exits 1 when a note stays in the outbox because the issuer or the server did not take it, could not be reached, or did not say when it received the note, or because a file could not be moved out of the outbox. It exits 0 when every ready note was sent, rejected, or left waiting after a change, when no note waits, and when another run holds the push lock.

### Operator file

When a `sync` run received a `sync` token, it asks `GET {base}/{whoami route}`. A name in the answer must match `^[a-z0-9][a-z0-9-]{0,31}$`, and `sync` writes it to `<root>/operator` as the name and one line feed. An answer of `"operator": null` deletes the file. Any failure, such as a `404` from a server older than this route, leaves the file as it is. The file is a convenience for Claude, never a security control.

### Diagnostic report

A client tells the server what it did, so that the administrator can see why it sends no note. The client decides what it reports. The server never asks for a report, and nothing in its answer changes what `brainmaker` does. Only the administrator reads reports; no route gives a client a report back.

`sync`, `push`, `self-update`, `link`, and `unlink` append one line for each thing that they did to `<root>/diagnostics.jsonl`. A line is one JSON object:

```json
{"id":"9f86d081884c7d65","at_unix":1790683100,"command":"sync","code":"push.rejected","rule":"kind","count":3}
```

| Field | Rule |
|---|---|
| `id` | 16 lowercase hexadecimal characters, drawn at random. The server stores a line once. |
| `at_unix` | Seconds since the Unix epoch, within the years 2000 to 2099 |
| `command` | `sync`, `push`, `self-update`, `link`, or `unlink` |
| `code` | One word from a fixed list. The code values and the fields each carries are listed in [the server API](../server-api.md). |
| `cause` | Optional. `unreachable`, `http`, `credentials`, `scope`, `signature`, `order`, or `other` |
| `status` | Optional. The HTTP status of the answer, from 100 to 599 |
| `rule` | Optional. `symlink`, `not_a_file`, `unreadable`, `name`, `size`, `text`, `frontmatter`, `kind`, `domain`, or `server` |
| `count` | Optional. A number from 0 to 100000 |
| `hash` | Optional. A content hash of 8 lowercase hexadecimal characters |
| `version` | Optional. Two to four groups of digits joined by dots, such as `0.1.10`, and then at most `-` or `+` and 16 letters, digits, dots, and hyphens |

A step that worked and changed nothing leaves no line, except the content step, so every `sync` leaves one line at least. The fixed code words are `content.up_to_date`, `content.updated`, `content.unreachable`, `content.busy`, `content.failed`, `operator.failed`, `push.sent`, `push.rejected`, `push.settling`, `push.stopped`, `push.busy`, `push.failed`, `update.current`, `update.available`, `update.installed`, `update.no_build`, `update.failed`, `link.done`, `link.failed`, `unlink.done`, and `unlink.failed`. The rule `server` names a note that the server refused with `400` or `413`. Every other rule names a check of [the outbox](#outbox).

The log stays under 256 KiB. A run that takes it past that size cuts it to its newest 128 KiB, at the start of a line.

The report also carries the state of the machine, read from local files alone:

| Field | Value |
|---|---|
| `at_unix` | When the state was read |
| `software.version`, `software.platform` | The version of this program, and its platform key when that is the key of a published build |
| `content.installed_hash`, `content.installed_at_unix`, `content.present` | The hash and the time in `state.json`, and whether `content/` is a directory |
| `link.hook`, `link.block` | `present`, `absent`, or `unknown`: the `SessionStart` hook entry in `~/.claude/settings.json`, and the block in `~/.claude/CLAUDE.md`. `unknown` is a file that could not be read. |
| `link.skills` | How many links under `~/.claude/skills` name the content directory |
| `link.agent` | `present` or `absent` for the file of the hourly agent, or `none` on a system that has no agent |
| `outbox.waiting`, `outbox.rejected`, `outbox.sent` | The notes in `outbox/`, in `outbox/rejected/`, and under `outbox/sent/`, counted from the files |
| `outbox.ignored` | The entries directly in `outbox/` that `push` does not read as a note: a file with a name that does not end in `.md`, or a directory other than `sent/` and `rejected/`. A note in a directory is not read, and the directory counts as one entry. A name that starts with a dot does not count. `push` never sends such an entry and never rejects it, so nothing else shows it. |
| `outbox.last_push_at_unix`, `outbox.last_push_notes` | The values in `push.json` |
| `outbox.operator` | `true` when the `operator` file holds a name |

A value that does not exist is `null`. No field holds free text: every value is a word from a fixed list, a bounded number, a content hash, or a version. The report therefore holds no client identifier, no client secret, no token, no URL, no path, no note name, no note text, no reason of a rejection, and no error message.

`sync` sends the report after the outbox steps, to `POST {base}/{diagnostics route}`, with the `sync` token that the run already holds, inside a 10 second timeout. A run sends no report in these cases:

| Case | What happens |
|---|---|
| The run received no `sync` token | No request. The machine is offline, or has no credential. |
| The last report, or the last try, is younger than 30 minutes | No request. A `link` or an `unlink` that worked cuts this wait to 90 seconds from its end. |
| Another run holds `<root>/.diagnostics.lock` | No request |

A report carries at most 200 lines of the run log, the oldest first, and at most 64 KiB. The lines that did not fit go with the next report. The client reads the log back before it sends: the file must be a regular file and no symbolic link, a line of more than 512 bytes is skipped, and every line is parsed and checked against the rules above. Only the lines that pass are written into the report, so no byte of the file reaches the network unchecked.

On a `2xx` answer, the client writes `<root>/diagnostics.json` through a temporary file and a rename:

```json
{ "last_attempt_at_unix": 1790683200, "last_report_at_unix": 1790683200, "sent_through": "9f86d081884c7d65" }
```

`sent_through` is the `id` of the newest line that the server holds. On any other answer, and on no answer, the client changes `last_attempt_at_unix` and no other value. The lines stay for the next report, and the next try waits 30 minutes too. A report that fails prints nothing, with or without `--quiet`; a report that the server stored prints one line, which `--quiet` hides. The report never changes an exit code. A run that received no `sync` token makes no request for it, so a machine that is offline waits no longer than before.

### Removal order

The administrator can order the removal of brainmaker from one machine, for example when a person leaves the team, with `admin retire`. The order is a signed document that names one client. The server stores it and gives it to that client in place of the content: `GET {base}/{latest hash route}` answers `410 Gone` with the signed envelope in the body. The signed payload holds these four fields and no other one:

```json
{"order":"remove","client_id":"the-client-id","outbox":"keep","issued_at":1791300000}
```

| Field | Rule |
|---|---|
| `order` | `remove`. The client knows no other order. |
| `client_id` | The client that must obey. The client compares it with its own identifier. |
| `outbox` | `keep` leaves `outbox/` in place, with every note in it. `remove` takes it away, sent notes and unsent notes alike. |
| `issued_at` | The time of signing, in seconds since the Unix epoch. A record for the administrator. Nothing acts on it. |

The envelope, its signature format, and how the server stores and serves an order are described in [the server API](../server-api.md). `sync` obeys an order only when all of these are true. Otherwise the content check fails as it does for a server that cannot be reached: the installed content stays, and the run goes on.

| Check | Refusal in the run log |
|---|---|
| A key in `REMOVAL_KEYS` signed the exact bytes of the payload | `content.unreachable`, cause `signature`, status `410` |
| The payload holds the four fields above and no other one | `content.unreachable`, cause `other`, status `410` |
| `order` is `remove`, and `issued_at` is a time between 2000 and 2099 | the same |
| `client_id` is the identifier of this client | the same |

A build with no key in `REMOVAL_KEYS` refuses every order. A content key and a software key sign no order. The order has no end date: a client obeys it at every `sync`, on every machine that still holds its credential. So a client ID that received an order is spent.

When `sync` obeys, it does these steps and nothing after them. It asks no operator name, sends no note, and sends no diagnostic report.

1. It prints `The administrator of this brainmaker ordered its removal from this machine.` to standard output, past `--quiet`.
2. It waits up to 30 seconds for the install lock, so that a run that installs content ends first. When the lock stays held, it removes nothing, prints `Another brainmaker run is installing content, so nothing was removed. The next sync removes brainmaker.`, and exits 0. The hook and the agent are still there, so the next `sync` obeys.
3. It removes what [uninstall removal](#uninstall-removal) removes, with no question, from the default Claude directory: the skill links, the hook, the `CLAUDE.md` block, and everything under the root. A skill link, a hook, or a block that it cannot remove, such as a block in `CLAUDE.md` that lost one of its two marker lines, stays as it is, and everything else still goes. The hourly LaunchAgent of a Mac stays for step 5. The lines for each path follow `--quiet`.
4. It sends the removal report to `POST {base}/{diagnostics route}/removal`, with the `sync` token that the run holds in memory. A report that fails changes nothing.
5. On a Mac, it deletes `~/Library/LaunchAgents/it.damac.brainmaker.plist`, and then unloads the agent with `launchctl bootout gui/<uid>/it.damac.brainmaker`. This step is the last one that changes anything. The hourly agent is the usual caller of this `sync`, and launchd stops a run when it unloads the agent that started it, so nothing may be left to do. A removal that failed in step 3 never reaches this step: the agent stays, and its next run tries again.
6. It prints `brainmaker is removed from this machine.`, then `A part of brainmaker stays in the Claude directory: <reason>` for each part that step 3 left there, then `The directory <root> stays, with what brainmaker did not remove.` when the root stays, and then how many notes that were never sent stay in the outbox, or went with it. A run that its own agent started can end in step 5, before these lines.

The removal report is JSON, and every value in it is a word from a fixed list or a bounded number:

```json
{"schema":1,"outcome":"removed","root":"kept","notes_unsent":2}
```

| Field | Value |
|---|---|
| `schema` | `1` |
| `outcome` | `removed` when everything of brainmaker under the root is gone, or the root stays for a reason in `root`. `failed` when the removal stopped on an error under the root, or when the root carries no mark of brainmaker. No word tells the server that a part stayed in the Claude directory. |
| `root` | `removed` when the root directory is gone. `kept` when it stays: for the outbox, for a file that brainmaker did not write, or on Windows for the program that ran. Absent with `failed`. |
| `notes_unsent` | The notes that waited and the notes that were rejected, at most 100000. They stayed with the outbox, or went with it. Absent with `failed`. |

`link` writes both hook commands into one `SessionStart` group, and Claude Code starts the matching hooks of an event in parallel ([hooks documentation](https://code.claude.com/docs/en/hooks.md), section "Hook handler fields"), so both commands start together. In the session start that obeys a removal order, `session-context` waits for `sync` as it does in any session start, then usually finds no content and prints `{}`. It can still print the old content when it reads the files just before the removal deletes them. A Claude session that is already open keeps the hook that it loaded, and the hook fails there too until the session restarts. The hourly agent of the administrator's own Mac runs `self-update` alone, so that machine obeys an order only at a `sync` that a person runs.

### Admin retire

`admin retire <OPERATOR>` takes brainmaker off every machine of one person. One order names one client, so the command signs one order for each client that the fleet view gives to `OPERATOR`. `admin retire --client <CLIENT-ID>` does the same for one client, registered or not. The parser requires an operator or `--client`, and not both. The command works in this order, and stores nothing before step 5:

1. It reads the fleet view, and for each retired client the removal that the server holds. A client that already holds an order gets no second one: the command prints `<client ID> already holds a removal order, stored at <time>. It keeps the outbox.` or `<client ID> already holds a removal order, stored at <time>. It removes the outbox too.` When every client holds one, it prints `Nothing to store.` and exits 0, unless `--remove-outbox` was given and one of those orders keeps the outbox.
2. It reads the removal key: `--key <PATH>`, or `removal-signing.key` under the root, which is `~/.brainmaker/removal-signing.key`. The file holds a PKCS#8 Ed25519 key as hexadecimal, as `brainmaker-sign keygen` writes it. No command writes or removes that file, and `uninstall` leaves it with the root.
3. It signs a probe with the key, and checks it against `REMOVAL_KEYS`. A key that this build does not trust stops the run, and the error names the public key: no client of this build would obey an order from it.
4. It prints each client with its last sync, its version, and its platform, says what goes, and asks `Retire N client(s)? [y/N]`. Only `y` or `yes` goes on. With no terminal on standard input, the command fails, unless `--yes` is given. The question prints past `--quiet`.
5. For each client, it signs an order with the time now, and sends it to `PUT {base}/{admin clients route}/<client_id>/removal` with its `outbox:read` token. It prints `Stored the removal order for <client ID>. The server retired the client, and gives it no content.` After the orders are stored, for each client whose last sync named a version older than 0.1.10 it prints `<client ID> runs brainmaker <version>, and removal orders came with 0.1.10. It keeps its content until it updates, and obeys at the first sync after that.`
6. It prints `Each client removes brainmaker at its next sync. Read where each removal stands with admin diagnose.` when at least one target is not too old, or `Read where each removal stands with admin diagnose.` alone when every target is too old. It then says when to revoke the client.

`--remove-outbox` writes `"outbox":"remove"` into each order. Without it the order says `keep`.

| Failure | Result |
|---|---|
| The key file is absent, is not hexadecimal, or is not a PKCS#8 Ed25519 key | The run exits 1, and nothing is stored |
| `REMOVAL_KEYS` of this build does not hold the key | The same |
| The server knows no client of that operator, or no client with that ID | The same |
| The answer to the question is not `y` or `yes` | `Nothing was stored.`, and the run exits 0 |
| The server refuses an order, or has no route for one | The run exits 1 at that client. The orders before it are stored, and the next run skips them. |
| `--remove-outbox` was given, and a selected client already holds an order that keeps the outbox | Orders for the other selected clients are stored first, as usual. Then the run prints that the order was stored without `--remove-outbox` and exits 1; that client gets no second order, and its outbox stays. |
| The issuer does not grant `outbox:read` | `this credential cannot read the outbox`, and the run exits 1 |

The command changes nothing on the administrator's machine. A client that the server retired is never restored, so check the list before answering. Read where a removal stands with `admin diagnose`, and revoke the client at the issuer only after it reported the removal: a client that the issuer refuses never asks, and never receives the order. A client older than the first version with removal orders keeps what it has and obeys after it updates; on Windows and Linux nothing updates it but a person who runs `self-update`. A copy of the content that a person made elsewhere stays, as does the program file that they downloaded. A machine that never starts a Claude session and has no hourly agent never asks the server and never receives the order.

### Admin diagnose

`admin diagnose <OPERATOR>` or `admin diagnose --client <CLIENT-ID>` reads the fleet view, and then the diagnostics of each selected client. For a retired client it also reads `GET {base}/{admin clients route}/<client_id>/removal`. The parser requires an operator or `--client`, and not both. Without `--json` it prints one block for each client. A value that the server does not know prints as `-`.

```text
operator-one  brainmaker-sync-operator-one
  server    last sync 2026-10-05T10:00:03+02:00  version 0.1.10  notes stored 0
  report    received 2026-10-05T10:00:04+02:00  read on the client at 2026-10-05T10:00:02+02:00
  software  0.1.10  darwin-arm64
  content   a377aa94  installed 2026-10-01T09:00:00+02:00  present
  link      hook absent  block absent  skills 0  agent present
  outbox    waiting 0  rejected 0  sent 0  ignored 0  last push -  operator named
  finding   The SessionStart hook of brainmaker is not in the Claude settings of that machine. No Claude Code session there reads the briefing or learns of the outbox, so Claude writes no note. Run link on that machine. The admin's own install has no hook on purpose. Cowork does not run the SessionStart hook. For an operator who works in Cowork, check that the project links the folder ~/.brainmaker, that the instructions of the project tell Claude to read the briefing and to write the note in the outbox, and that the operator starts the work in that project.
  log       2026-10-05T10:00:02+02:00  sync  content.up_to_date  a377aa94
  log       2026-10-05T09:00:01+02:00  self-update  update.current  0.1.10
```

| Line | Source |
|---|---|
| The first line | The operator, or `unregistered`, the client ID, and `retired` for a retired client: the fleet view |
| `server` | What the server saw: the last sync, the version in its `User-Agent`, and the notes of this client that the server holds |
| `removal` | Only for a client with a removal order: when the server stored the order, what it says about the outbox, when the server first gave it to the client, and what the client reported: `removed` or `failed`, the time, `root removed` or `root kept`, and the notes that were never sent |
| `report` | When the server received the last report, and the clock of the client when it read its state. `none` when the server holds no report. |
| `software`, `content`, `link`, `outbox` | The state in that report |
| `finding` | One line for each cause that the command found, or `none` |
| `log` | The run log, newest first: the time on the client, the command, the code, and each value that the line carries |

The command names these causes:

| Finding | When |
|---|---|
| The client stopped syncing | The client is not retired, and the last sync is more than 7 days before `generated_at` of the fleet view. The finding says when it last synced, how many days before the server's answer, and that the machine can be off, its hook or its hourly agent can be gone, or the issuer can refuse its credential. Everything below is as old as that. It comes before the findings of the report. |
| The client is too old to send notes | The server holds no report, and the last sync named a version older than 0.1.8, the first one with `push` |
| The server holds no report | The server holds no report, and the last sync named another version, or none. For a client that stopped syncing, the finding says that the server deletes a report 30 days after it came, unless its operator chose another time, so an old one can be gone, and to run `sync` on that machine to get a new one. |
| The server never saw this client sync | The fleet view holds no last sync |
| The report is older than the syncs | The last sync is more than a day after the last report. The state can then be old. |
| The `SessionStart` hook is absent | `link.hook` is `absent`. `link` never ran, or `unlink` ran. The administrator's own install has no hook on purpose. The finding also says what to check for an operator who works in Cowork. |
| brainmaker could not read the Claude settings | `link.hook` is `unknown`. The report does not say whether the `SessionStart` hook is there. |
| Notes broke a rule | `outbox.rejected` is above 0. The finding names each rule that the run log holds, with its count. |
| Notes wait | `outbox.waiting` is above 0. The finding names what the newest push line of the run log says. Because a failed token request and a failed upload both log `http`, HTTP statuses name the server or the issuer; `other` tells the administrator to run `brainmaker push` on that machine. |
| Entries in the outbox are not notes | `outbox.ignored` is above 0. Something wrote a file with another ending than `.md`, or wrote into a folder. `push` never sends such an entry and never rejects it. |
| No note was ever written | The hook is not absent, no note waits, none was rejected, none was sent, no entry is ignored, and the server holds none. The finding also says what to check for an operator who works in Cowork. |
| The registry names no operator, or the client is retired | The fleet view says so. The server refuses the notes of such a client. |
| A removal order waits | The server holds an order, and the client asked for no content since. A client that the issuer no longer accepts never receives the order. |
| The client has the order and reported no removal | The server gave the order to the client. The finding names why: the last sync named a version older than 0.1.10, the first one with removal orders; or the run log holds a `410` line with the cause `signature`, so no removal key of that build signed the order. The order stays, and the client obeys it at the first sync after its brainmaker is a build that holds the key. On a Mac with the hourly agent that happens by itself after the next release; on any other machine someone must run `brainmaker self-update` there. When that is not possible, someone must run `brainmaker uninstall` there. With another cause, the client refused the order for its shape or for its client ID. |
| The removal stopped part-way | The client reported `failed`. Files of brainmaker can remain. On a Mac, the hourly agent tries again while the program copy is there, so do not revoke the client before it reports the removal. On any other platform, nothing runs `sync` again once the hook is gone, so someone must run `brainmaker sync` or `brainmaker uninstall` on that machine. When the platform is absent, the finding names both cases. |
| brainmaker removed itself | The client reported `removed`. The finding says when, whether the root directory stays, and how many notes that were never sent stayed or went. |
| That machine runs an older version | The reported version is older than the version of this program |
| The server dropped lines | `events_dropped` is above 0 |

Cowork does not run the `SessionStart` hook, so `link` does not connect a Cowork session to the content, and the report says nothing of a Cowork project. There, the project must link the folder `~/.brainmaker`, and the instructions of the project must tell Claude to read `content/CLAUDE.md` and to write the end-of-session note in `outbox/`. A client whose operator works in Cowork with no such instructions syncs, holds the hook, and sends no note: the report then reads as an outbox that never held a note. So that finding, and the finding for an absent hook, end with what to check in Cowork.

For a client with a removal order, the retirement and the removal are the only two findings. The report of that machine is older than its removal, so what it says about the hook and the outbox names no cause.

With `--json`, the command prints an array with one object for each client. It holds `client_id`, `operator`, `retired`, `removal`, `last_sync_at`, `brainmaker_version`, `notes_stored`, `report`, `findings`, and `events`, and a key without a value is left out. Every time passes through as the server sent it. The command refuses a body of another shape: a field or a word that it does not know, a time, a version, or a content hash of another shape, and the diagnostics of another client than the one it asked for.

`admin diagnose` exits 1 when the server registers no client to the operator, when it does not know the client, and when it has no diagnostics route. A server older than that route answers `404`, and the error says so. `--limit` sets the number of run log lines printed for each client; the default is 20, while the findings always read up to 1000 lines from the server.

### Admin pull-outbox

`admin pull-outbox <DIR>` writes each note that waits on the server into `DIR`, and marks it as collected. The parser requires `<DIR>`.

1. `DIR` must be a directory. Otherwise the command writes nothing and exits 1.
2. The command takes `<root>/.admin.lock` without waiting, and removes every `.brainmaker-pull-*` file in `DIR`: the temporary file of a run that was stopped. It exits 1 when another admin command holds `.admin.lock`.
3. It reads a page of notes from `GET {base}/{admin outbox route}?limit=<N>`. It asks for 100 notes at first, then 100 plus the number of notes that failed in this run and still wait, at most 200. When a page is larger than the 8 MiB cap, it asks again with half as many notes and keeps that smaller size for the rest of the run; a page size of 1 that is still too large fails the command.
4. For each note it checks again the operator, the client ID, the note name, `received_at`, the kind, the domain, each flag, the size, and the SHA-256 of the text. A note that fails one stays on the server.
5. It names the file `<YYYY-MM-DD>-<operator>-<name>`, where the date is the first 10 characters of `received_at`. The date is the day the server received the note in the server's time zone, and the name starts with the operator's own date, so the file name holds two dates.
6. It sets `author: <operator>` and `review_flags: [<flags>]`, or `review_flags: []`, in the frontmatter. Both lines always go right after the opening `---`, where no line of the operator can hide them in a quoted value. Every other `author` and `review_flags` key goes, with the indented and list lines under it, and so do indented and list lines before the first key. The note's own line end is kept. A note whose frontmatter holds a line break other than LF or CRLF stays on the server, because a YAML reader could find a second key behind it.
7. It writes a temporary file in `DIR`, flushes it, and hard-links it to the final name, so an existing file is never replaced. A name that holds the same bytes counts as written. A name that holds other bytes gets `-2`, `-3`, and so on before `.md`.
8. On Unix, it flushes `DIR` so the new file names survive a power loss; a file system that does not support flushing a directory counts as done. It then posts the ids of the notes on disk to `POST {base}/{admin outbox route}/ack`, and reads the next page.
9. When a full page brings no note to disk and a larger page is possible, it asks once with the larger page and stops if that brings nothing to disk. Otherwise it stops at a page with no note, at a page that brings no note to disk when the page was not full or could not grow, or after 1000 notes (printing a line that more notes can wait). A page that holds only notes this run already marked as collected ends the run with exit code 1. When 200 or more notes at the head of the list all fail, or when a full page of the smaller size brings no note to disk, it logs that they hide the notes behind them.

`admin pull-outbox` exits 1 when a note could not be written. That note stays on the server, unacknowledged, for the next run. Because it marks each note as collected, a second admin who runs it takes notes away from the first.

### Admin status

`admin status` prints the fleet: without `--json`, one line per operator, then one line per client that no operator holds. A value the server does not know prints as `-`. An operator whose clients are all retired prints `<operator>  retired  <n> client(s)  sent in 7 days <n>` in place of the row of dashes. A retired client that no operator holds prints `retired` after its client ID.

```text
operator-one  last sync 2026-09-29T20:00:03+02:00  version 0.1.10  platform darwin-arm64  waiting 0  sent in 7 days 3
unregistered  brainmaker-sync-old  last sync 2026-09-20T09:00:00+02:00  ip 198.51.100.4
operator-two  retired  1 client(s)  sent in 7 days 0
unregistered  brainmaker-sync-old-2  retired  last sync 2026-09-20T09:00:00+02:00  ip 198.51.100.5
```

With `--json`, the command prints this shape. A key without a value is left out.

```json
{
  "generated_at": "2026-09-29T21:00:00+02:00",
  "bundle": { "version": "a377aa94", "published_at": "2026-09-29T18:00:00+02:00", "files": 641 },
  "operators": {
    "operator-one": {
      "client_id": "brainmaker-sync-operator-one",
      "platform": "darwin-arm64",
      "brainmaker_version": "0.1.10",
      "content_version": "a377aa94",
      "last_sync_at": "2026-09-29T20:00:03+02:00",
      "last_push_at": "2026-09-29T18:12:40+02:00",
      "notes_pushed_total": 12,
      "notes_pushed_7d": 3,
      "outbox_pending": 0,
      "clients": [
        {
          "client_id": "brainmaker-sync-operator-one",
          "retired": false,
          "platform": "darwin-arm64",
          "brainmaker_version": "0.1.10",
          "content_version": "a377aa94",
          "last_sync_at": "2026-09-29T20:00:03+02:00",
          "last_ip": "203.0.113.7"
        }
      ]
    }
  },
  "unregistered": [
    { "client_id": "brainmaker-sync-old", "retired": false, "last_sync_at": "2026-09-20T09:00:00+02:00", "last_ip": "198.51.100.4" }
  ]
}
```

| Field | Source |
|---|---|
| `last_sync_at` | The server's `last_seen_at` |
| `client_id`, `platform`, `brainmaker_version`, `content_version`, `last_sync_at`, `outbox_pending` | The operator's most recently seen client that is not retired |
| `last_push_at`, `notes_pushed_total`, `notes_pushed_7d` | All of the operator's clients |
| `platform` | Brainmaker's platform key, such as `darwin-arm64` |
| `retired` | Whether the server marks the client retired, for an operator's client or an unregistered one |

`waiting` and `outbox_pending` are the counts that the client named at the start of its last sync, before that sync sent its notes, so a healthy machine can show notes that it sent a moment later.

Every time passes through as the server sent it, in its report time zone with the offset. The command checks the shape of each time, and compares two times by the instant that each one names. With `--json`, the command prints JSON on standard output and every other line goes to standard error.

### Admin syncs

`admin syncs <OPERATOR>` or `admin syncs --client <CLIENT-ID>` prints one line per sync, newest first: the time, the client ID, the status that `content/latest` answered, the IP address, the platform, the version, and the installed content. The parser requires an operator or `--client`, and not both.

```text
2026-09-29T20:00:03+02:00  brainmaker-sync-operator-one  200  203.0.113.7  darwin-arm64  0.1.10  a377aa94
```

With `--json`, the command prints the rows as a JSON array. Each row holds `client_id`, `id`, `at`, `status`, `ip`, `user_agent`, `platform`, `brainmaker_version`, `content_version`, and `outbox_pending`, and a key without a value is left out. `--limit <N>` sets the number of rows, from 1 to 1000. The default is 50. With `--json`, JSON goes to standard output and every other line goes to standard error.

## OPTIONS

| Option | Argument | Applies to | Effect |
|---|---|---|---|
| `--force` | none | `sync`, `self-update` | With `sync`, download and extract even when the content is up to date, and install a release whose sequence is not higher than the installed one. With `self-update`, reinstall the same version. |
| `--check` | none | `self-update` | Report the newer version and install nothing. |
| `--no-update-check` | none | `sync` | Skip the software version check. |
| `-y`, `--yes` | none | `uninstall`, `admin retire` | Do it without asking first. |
| `--config` | `<PATH>` | all but `uninstall`, which rejects it | Import the provisioning file at `PATH`. |
| `--keep-config` | none | all but `uninstall`, which rejects it | Do not remove the provisioning file after the import. |
| `--dir` | `<PATH>` | all | Use `PATH` as the root instead of `~/.brainmaker`. |
| `--url` | `<URL>` | all but `uninstall`, which rejects it | Use `URL` as the API base. |
| `--claude-dir` | `<PATH>` | `link`, `unlink`, `uninstall` | Write to `PATH` instead of `~/.claude`. The LaunchAgent is then left alone, unless `--agent-dir` is also given. |
| `--agent-dir` | `<PATH>` | `link`, `unlink`, `uninstall` | Write the LaunchAgent to `PATH` instead of `~/Library/LaunchAgents`, and do not load it. |
| `--json` | none | `status`, `admin status`, `admin syncs`, `admin diagnose` | Print JSON on standard output. Every other line goes to standard error. |
| `--endpoints` | none | `status`, together with `--json` | Add the two URLs in use and the reasons of a failed check to the document. |
| `--limit` | `<N>` | `admin syncs`, `admin diagnose` | With `admin syncs`, print at most `N` rows, from 1 to 1000. Default: 50. With `admin diagnose`, print at most `N` lines of the run log of each client; the findings still read up to 1000 lines from the server. Default: 20. |
| `--client` | `<CLIENT-ID>` | `admin syncs`, `admin diagnose`, `admin retire` | Name one client instead of an operator. |
| `--remove-outbox` | none | `admin retire` | The removal order also removes the outbox on that machine, with every note in it, sent or not. |
| `--key` | `<PATH>` | `admin retire` | Sign with the removal key at `PATH` instead of `removal-signing.key` under the root. |
| `-q`, `--quiet` | none | all | Print errors only. |
| `-h`, `--help` | none | any | Print the help text and exit 0. After `admin`, print the admin help text and exit 0. |
| `-V`, `--version` | none | any | Print `brainmaker <version>` and exit 0. |

The parser enforces the "Applies to" column. An option given with another command exits 1 with `<flag> has no effect with <command>; run brainmaker --help`. `status --endpoints` without `--json` exits 1 with `--endpoints needs --json`.

`--config`, `--dir`, `--url`, `--claude-dir`, `--agent-dir`, `--limit`, `--client`, and `--key` take a value, and each one fails:

- when the value is absent, with `<flag> needs <noun>`, where `<noun>` is a path, URL, number, or client ID;
- when the value starts with a hyphen, because that is the next option. For a path, the message tells you to write it as `./<value>`;
- when the option is given twice, with `<flag> is given twice; give it once`.

A switch such as `--quiet` may be given twice. `--limit` fails with `--limit takes a whole number from 1 to 1000, got <value>` when its value is not an integer in that range. For `uninstall`, `--config`, `--keep-config`, and `--url` fail with `<flag> has no effect with uninstall, which loads no settings`.

## ENVIRONMENT

Each variable overrides the sealed value for its own key. Supply all three credential variables, or none of them; none of them means no `Authorization` header. The empty value counts as absent, and a value is trimmed. The merged set is checked, so an environment variable can complete a stored credential, and an environment variable alone cannot leave one half configured. Precedence for the base URL, strongest first: `--url`, then the environment, then the sealed store. [brainmaker.env(5)](brainmaker.env.md) gives the rules and defaults of every key.

| Variable | Default | Description |
|---|---|---|
| `BRAINMAKER_API_BASE` | the sealed value | Base of every content and software route. The TLS rule of [brainmaker.env(5)](brainmaker.env.md) applies. |
| `SWETSI_JWT_ENDPOINT` | the sealed value | Base of the OAuth2 routes. The same TLS rule applies. |
| `SWETSI_CLIENT_ID` | the sealed value | Client identifier for the token request; printable ASCII, no colon. |
| `SWETSI_CLIENT_SECRET` | the sealed value | Client secret for the token request; printable ASCII. |
| `SWETSI_TOKEN_PATH` | `oauth2/token` | Token route, under `SWETSI_JWT_ENDPOINT`. |
| `BRAINMAKER_CONTENT_LATEST_PATH` | `content/latest` | Route that returns the latest content hash, under `BRAINMAKER_API_BASE`. |
| `BRAINMAKER_CONTENT_ARCHIVE_PATH` | `content/{hash}.zip` | Route that returns one content archive. |
| `BRAINMAKER_SOFTWARE_MANIFEST_PATH` | `software/brainmaker` | Route that returns the signed software manifest. |
| `BRAINMAKER_SOFTWARE_BINARY_PATH` | `software/brainmaker-{version}-{platform}{ext}` | Route that returns one replacement binary. |
| `BRAINMAKER_OUTBOX_PATH` | `outbox` | Route that receives one note; the note name follows it as one more path segment. |
| `BRAINMAKER_WHOAMI_PATH` | `whoami` | Route that names the operator of this client. |
| `BRAINMAKER_DIAGNOSTICS_PATH` | `diagnostics` | Route that receives the diagnostic report; `/removal` under it receives the removal report. |
| `BRAINMAKER_ADMIN_OUTBOX_PATH` | `admin/outbox` | Route of the notes that wait for the administrator; the acknowledgement is `/ack` under it. |
| `BRAINMAKER_ADMIN_CLIENTS_PATH` | `admin/clients` | Route of the fleet view; `/<client_id>/syncs`, `/<client_id>/diagnostics`, and `/<client_id>/removal` live under it. |
| `BRAINMAKER_CONFIG` | unset | Path of the provisioning file to import. An empty value counts as absent, and a path that is not a file is an error. |
| `BRAINMAKER_CONFIG_KEY` | a development key | Build-time only. Seals the stored settings. |

The two admin route keys are read by the configuration code and are included here, although `brainmaker --help` lists eight route variables. No package carries the two admin keys, the administrator's included, so the admin commands use the defaults; set a key only for a server that names the admin routes differently. The provisioning keys can also appear in the environment with the same rules; `SWETSI_TOKEN` is refused when set and none of the three credential keys is present, and `SWETSI_API_BASE` is refused when set and `BRAINMAKER_API_BASE` is absent. The signing tool reads `BRAINMAKER_SIGNING_KEY`; see [brainmaker-sign(1)](brainmaker-sign.md).

## FILES

Under the root, which defaults to `~/.brainmaker` and changes with `--dir`:

`content/`
: The extracted content, replaced atomically after a verified download.

`state.json`, `state.json.tmp`
: The installed content hash and its installation time, and its temporary file.

`confidential/config.enc`, `confidential/config.tmp`
: The sealed settings and the temporary file of an import. The store is recognized by its sealed header.

`outbox/`
: The directory where the operator's Claude writes notes. It has mode 0700.

`outbox/sent/<YYYY-MM>/`, `outbox/rejected/`
: Sent notes, grouped by the month the server received them, and rejected notes beside `<name>.reason.txt` files. Version 0.1.12 and older also wrote `sent/unknown/`, for an answer without a usable `received_at`. The server may not hold a note in that folder.

`operator`, `operator.tmp`
: The operator name that the last `sync` received from `whoami`, and its temporary file.

`push.json`, `push.json.tmp`
: The time and count of the last push that sent a note, and its temporary file.

`diagnostics.jsonl`, `diagnostics.jsonl.tmp`
: The run log, at most 256 KiB after rotation, and its temporary file.

`diagnostics.json`, `diagnostics.json.tmp`
: The last attempt and last stored report times and `sent_through`, and its temporary file.

`agent.log`
: The output of the hourly LaunchAgent, one date line per run and the errors, if any. `sync` cuts it in place to at most the last 256 KiB, from the start of a line, when it is over 1 MiB.

`bin/brainmaker`, `bin/.brainmaker*`
: The program copy that the Claude hook runs, and temporary files that `link` or `self-update` leave beside it.

`removal-signing.key`
: The administrator's PKCS#8 Ed25519 removal key as hexadecimal, when `admin retire` is run without `--key`. No command writes or removes this file; `uninstall` leaves it with the root.

`.lock`, `.session.lock`, `.update.lock`, `.outbox.lock`, `.admin.lock`, `.diagnostics.lock`
: The content install and skill link refresh, the shared session lock that `session-context` waits for, the binary update, the outbox push, the admin collection, and the diagnostic report locks.

`.staging/`, `.trash/`, `.download.zip`
: Temporary directories and the archive of a content install.

Under the Claude directory, which defaults to `~/.claude` and changes with `--claude-dir`:

`skills/<name>`
: One symbolic link per shipped skill, pointing into the content directory. `link` and `sync` keep the links in line with the content and remove a link whose skill the content no longer ships; a real directory at the skill name and a link to another target stay untouched. `unlink` and `uninstall` remove only links into the content directory.

`settings.json`
: Claude settings with the `hooks.SessionStart` group that `link` writes. The two hook entries are marked with `# brainmaker-link`.

`CLAUDE.md`
: Claude instructions with the marked block between `<!-- brainmaker-link: start -->` and `<!-- brainmaker-link: end -->`.

On macOS:

`~/Library/LaunchAgents/it.damac.brainmaker.plist`
: The hourly LaunchAgent that runs `self-update` and `sync`. `--agent-dir` writes the property list to another directory and does not load it.

Provisioning file candidates, searched in order: `--config <PATH>`, `$BRAINMAKER_CONFIG`, `brainmaker.env` then `.brainmaker.env` next to the binary, and `brainmaker.env` then `.brainmaker.env` in the working directory on the first run only. A bare `.env` is never read.

## EXIT STATUS

| Code | Meaning |
|---|---|
| 0 | The content is up to date, or the update succeeded; the command ran to its end |
| 1 | The command failed. A failed check or download leaves the previous content and the previous program in place. |

Two failures exit 1 after the new files are in place:

- `sync` installed the new content and cannot write `state.json`. The next `sync` finds the old hash or none there, installs the release again, and writes the file. If the failed run used `--force` to install a release whose sequence is not higher, the next run needs `--force` too.
- `self-update` replaced the running program and cannot replace the copy at `<root>/bin/brainmaker`. The next `self-update` with the new program replaces that copy; `--check` does not.

A line that cannot be written changes no exit code: the run goes on, and the command still does its work. A JSON document, the version, the help, or the session context that cannot be written exits 1 with `error: cannot write to standard output`. A reader that closed the pipe is no error. A question that cannot be printed exits 1.

A failed software check during `sync` does not change the exit code. `brainmaker` prints `notice: cannot check for a software update: ...` to standard error and exits 0, because the content is already in place. `--quiet` suppresses that notice.

A server that `sync` cannot reach is treated the same way while content is installed: `brainmaker` prints `notice: cannot check the latest content version: ...` and `notice: the installed content <hash> stays in place.` to standard error, and exits 0. With nothing installed, or with `--force`, the failure exits 1.

A `sync` that obeys a removal order exits 0 when the removal ran to its end, and 1 when it stopped part-way. A removal order that this client does not trust is a server that it cannot reach: the content stays, and the exit code is 0.

A `sync` that waits 30 seconds for the install lock of another run, and still finds it held, is treated the same way while content is installed: `brainmaker` prints `notice: another brainmaker run is installing content.` and `notice: the installed content <hash> stays in place.` to standard error, and exits 0. `--quiet` suppresses both lines. With nothing installed, or with `--force`, it exits 1. A `self-update` that cannot take the update lock within 30 seconds exits 1.

A `sync` exits 1 when the server offers a release with another hash whose sequence is not higher than the installed one. The content stays as it was. `--force` installs that release.

The outbox steps of `sync` never change its exit code. A failure of `whoami` or of the push prints one `notice:` line to standard error, which `--quiet` hides, and the content result decides the code. A failed content step does not stop the outbox steps: they run first, and the content error is then returned.

`push` exits 1 when a note stays in the outbox because the issuer or the server did not take it, could not be reached, or did not say when it received the note, or because a file could not be moved out of the outbox. It exits 0 when every ready note was sent, rejected, or left waiting after a change, when no note waits, and when another run holds the push lock.

The diagnostic report never changes an exit code, and a report that fails prints nothing, with or without `--quiet`. A report that the server stored prints one line, which `--quiet` hides. A run that received no `sync` token makes no request for it, so a machine that is offline waits no longer than before.

`admin pull-outbox` exits 1 when a note could not be written. That note stays on the server, unacknowledged, for the next run. It also exits 1 when `DIR` is not a directory, when another admin command holds `.admin.lock`, when flushing `DIR` fails, and when the server offers a page holding only notes this run already marked as collected. Every admin command exits 1 when the issuer does not grant the scope `outbox:read`, with `this credential cannot read the outbox`.

`admin diagnose` exits 1 when the server registers no client to the operator, when it does not know the client, and when it has no diagnostics route. A server older than that route answers `404`, and the error says so.

`admin retire` exits 1 when the key file is absent, not hexadecimal, not a PKCS#8 Ed25519 key, or not in `REMOVAL_KEYS` of this build; when the server knows no client; when the server refuses an order or has no route for one; when `--remove-outbox` is given and a selected client already holds an order that keeps the outbox (after any new targets are stored); and when the issuer does not grant `outbox:read`. It exits 0 and prints `Nothing was stored.` when the answer is not `y` or `yes`, and exits 0 with `Nothing to store.` when every selected client already holds an order that matches the request.

`uninstall` exits 0 and removes nothing when the answer to its question is not `y` or `yes`. It exits 1 when standard input is not a terminal and `--yes` is absent, and when it rejects `--config`, `--keep-config`, or `--url`. A removal that fails part-way exits 1 with part of the install already gone; run the command again to finish.

`link` and `unlink` exit 1 when `settings.json` or `CLAUDE.md` exists but cannot be read as text, when `CLAUDE.md` holds a marker pair that is not one start marker followed by one end marker, when `link` cannot learn the role of the credential from the issuer, and when `link` is given a path of the program or root that holds a control character. A `status` that cannot reach the server prints `<unknown>` and `cannot check` and exits 0, and with `--json` it prints `null` and `cannot_check` and exits 0. `status`, `session-context`, `-h`, `--help`, `-V`, and `--version` exit 0 on success; every command that loads settings exits 1 when no usable settings exist.

## EXAMPLES

First run with a provisioning file next to the binary:

```sh
brainmaker
```

Read the current state without changing anything:

```sh
brainmaker status
```

Read whether the content is current, for a script:

```sh
brainmaker status --json | jq -r .content.state
```

Send the notes in the outbox now:

```sh
brainmaker push
```

Bridge the content into Claude and install the hourly agent on macOS:

```sh
brainmaker link
```

Check for a newer build against a staging server:

```sh
brainmaker self-update --check --url https://api.example.test/v1/brainmaker
```

Collect notes as the administrator:

```sh
brainmaker admin pull-outbox inbox/
```

Read the fleet and its sync log:

```sh
brainmaker admin status --json
brainmaker admin syncs operator-one --limit 20
brainmaker admin diagnose operator-one --limit 100
```

Retire the clients of a person who left, taking the outbox too:

```sh
brainmaker admin retire operator-one --remove-outbox --key ~/.brainmaker/removal-signing.key
```

Remove brainmaker and keep the outbox:

```sh
brainmaker uninstall --yes
```

## SEE ALSO

[brainmaker.env(5)](brainmaker.env.md),
[brainmaker-sign(1)](brainmaker-sign.md),
[the user and administrator guide](../guide.md),
[the HTTP server API](../server-api.md),
[the architecture reference](../architecture.md),
[the security reference](../security.md),
[the release guide](../releasing.md),
[the documentation index](../INDEX.md)
