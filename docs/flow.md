+++
title = "Runtime flows"
kind = "reference"
aliases = ["flow", "flows", "runtime-flows"]
verified = 2026-12-25
related = ["INDEX.md", "architecture.md", "server-api.md", "security.md", "man/brainmaker.md"]
+++

# Runtime flows

Ten runtime paths matter: loading the settings, getting an access token, the `sync` command, the
push of the outbox, the diagnostic report, the `self-update` command, `link` with its hourly agent,
the `uninstall` command, the removal order, and the admin commands. `status` reuses
the first two paths and then reads both remote endpoints without writing anything. Because it
writes nothing, an endpoint it cannot reach becomes a value it prints rather than a reason to exit.
`commands::status::collect` reads the clock once, and then every fact, into one `Snapshot`. Only
then does `status` print it, through `commands::status::print_text` as rows or, with `--json`, as the
one line that `commands::status::document::Document` holds. For an endpoint that it cannot reach,
the rows are `latest    <unknown>` and `state     cannot check: <reason>`, and the document holds
`null` and `cannot_check`. A removal order is a value too: both forms say that the order waits, and
`status` removes nothing.

## Settings load

Every command but `uninstall` starts here. `Config::load` runs before the dispatch in
`main::run`.

```mermaid
sequenceDiagram
    participant main
    participant config
    participant provision
    participant secretstore
    participant url
    main->>config: load(options, log)
    config->>config: make --dir absolute, else ~/.brainmaker
    config->>provision: find(--config, config.enc exists)
    alt a provisioning file was found
        provision-->>config: path
        config->>provision: read(path)
        config->>config: check_importable(settings)
        config->>secretstore: seal(text)
        config->>secretstore: write_owner_only(config.enc)
        config->>secretstore: open(config.enc)
        secretstore-->>config: KEY=VALUE text
        config->>config: compare with the settings of the file
        config->>config: remove the file unless --keep-config
    else no file, and config.enc exists
        config->>secretstore: open(config.enc)
        secretstore-->>config: KEY=VALUE text
    end
    config->>config: apply the environment, then --url
    config->>url: check_base_url(base)
    config->>provision: check_credential_set(the merged keys)
    config->>url: check_base_url(jwt endpoint)
    config-->>main: Config
```

Steps:

1. `Config::load` resolves the root through
   `Layout::resolve`: `--dir` made absolute, else `~/.brainmaker`.
2. `provision::find` searches up to four locations in order and returns the
   first hit. A `--config` or `$BRAINMAKER_CONFIG` path that is not a file fails the run. The fourth
   location, the working directory, is searched only while `config.enc` does not yet exist.
3. On a hit, `config::check_apart` refuses a file at the path of the store or of
   its temporary file. `config::read_settings` reads the file, and
   `config::check_importable` checks the credential values and the ten routes. A file
   that fails here changes nothing: the previous store and the file itself stay in
   place.
4. `config::read_settings` seals the parsed settings, and writes
   `confidential/config.enc` with mode `0600` inside a `0700` directory. It then opens the
   store again and compares the settings in it with the ones of the file. A store that does not
   open, or that differs, fails the run here, and the plain file stays.
5. `config::read_settings` logs a warning for each line of the file whose key this version
   does not know, by its number alone. It logs another when the system gives no machine identifier,
   because the store is then bound to the home directory path or to nothing.
6. `config::read_settings` removes the plain file. A failed removal logs a warning and
   the run continues, because the settings are already stored.
7. With no hit and an existing store, `config::read_settings` decrypts it. A store from
   another machine or another build fails here with a message that tells you to reimport.
8. `Config::load` lets `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`,
   `SWETSI_CLIENT_ID`, and `SWETSI_CLIENT_SECRET` override the stored values, and lets
   `--url` override the base URL again.
9. `Config::load` fails when no source supplied a base URL.
10. `Config::load` fails when the base URL is not `https://`, unless its host
    is this machine.
11. `Config::load` checks the merged credential set. Three keys, or none of
    them, passes. Any other count fails and names the missing keys. A configuration that still
    carries `SWETSI_TOKEN` and none of the three fails here.
12. `Config::load` builds the `Credentials`. It applies the TLS rule to
    `SWETSI_JWT_ENDPOINT`, and it refuses a credential value that cannot go into a header.
13. `Config::load` reads the ten routes, and the environment overrides one
    route at a time. Each absent key takes its default. A route that holds `://`, a `..` segment,
    or a space fails here, because it would leave the base URL.

`provision::check_renamed_keys` runs before steps 8 to 13 and fails when a configuration
still carries a key under its old name, such as `SWETSI_API_BASE`.

## Access token

`remote` calls `auth::bearer` before each request, with the scope that the
request needs: `sync` for every read. `outbox` calls it one time for a push, with
`outbox:write`, and sends every note of that push with the token that it gets. `diagnostics`
calls it with `sync` for the diagnostic report, and reads the token that the run already holds.
The first call
for a scope fetches, and every later call for it in the same run reads the cache. `link` calls
`auth::grants`, which calls `auth::bearer` and turns `invalid_scope` into `false`, to learn the role; see
[Link and the hourly agent](#link-and-the-hourly-agent).

```mermaid
sequenceDiagram
    participant remote
    participant auth
    participant cache as TokenCache
    participant JWT as token endpoint
    remote->>auth: bearer(config, scope)
    alt no credential is configured
        auth-->>remote: None, so no Authorization header
    else the cache holds a usable token for the scope
        auth->>cache: get(scope)
        cache-->>auth: token
        auth-->>remote: Bearer token
    else
        auth->>JWT: POST {jwt_endpoint}/{token route}, scope=<scope>
        JWT-->>auth: {"access_token": "…", "expires_in": 600}
        auth->>auth: check the token_type, then check_token(token)
        auth->>cache: put(scope, token, min(expires_in, 3600 s) - 30 s)
        auth-->>remote: Bearer token
    end
```

Steps:

1. `auth::bearer` returns `Ok(None)` when no credential is configured. The request
   then carries no `Authorization` header.
2. `auth::bearer` returns the cached token for the scope while it stays usable.
3. `auth::request_token` posts `grant_type=client_credentials&scope=<scope>` with HTTP
   Basic, and reads the response body up to 64 KiB. An answer of 400 or 401 whose `error` is
   `invalid_scope` becomes `auth::TokenError::InvalidScope` at `auth::reject`. A caller tests it
   with `auth::AuthError::is_invalid_scope` and tells it apart from every other failure.
4. `auth::request_token` refuses a `token_type` other than `Bearer`, in any case. A
   response with no `token_type` passes.
5. `auth::check_token` refuses a token that is empty, longer than 8192 bytes, or holds
   a character outside printable ASCII.
6. `auth::usable_lifetime` computes how long the client uses the token: `expires_in`, or
   600 seconds when the response has none, cut to at most one hour, less 30 seconds.
7. `auth::bearer` caches the token for that scope and that time. A lifetime that
   the clock cannot hold caches nothing, so the next request asks for a new token. The cache never
   reaches the disk.
8. `auth::received` answers whether this run received a token for a scope. The
   outbox steps of `sync` ask it for `sync`, because that token proves that the issuer answered.

A failed token request fails the command that asked for it. During `sync`, that happens before any
file changes, so `content/` stays as it was.

## Sync

```mermaid
sequenceDiagram
    participant commands
    participant schedule
    participant sync
    participant lock
    participant remote
    participant API
    participant archive
    participant state
    commands->>schedule: cut_log(root)
    commands->>sync: sync(config, force, log)
    sync->>sync: restore_stranded()
    sync->>remote: latest_release(config, report headers)
    remote->>API: GET {base}/{latest hash route}
    API-->>remote: {"payload": "...", "signature": "..."}
    remote-->>sync: Latest: a release, or a removal order
    alt the answer was 410 with a removal order that this client trusts
        sync-->>commands: Removal
    else the request failed, content/ exists and not --force
        sync-->>commands: Unreachable
    else hash matches state.json and content/ exists and not --force
        sync-->>commands: UpToDate
    else
        sync->>sync: check_order(installed sequence, offered sequence)
        sync->>lock: acquire(.lock, 30 s)
        alt the lock is still held, content/ exists and not --force
            sync-->>commands: Busy
        else
            sync->>state: read again, then check_order again
            sync->>remote: download_archive(hash, .download.zip)
            remote->>API: GET {base}/{content archive route}
            sync->>archive: extract(.download.zip, .staging)
            sync->>sync: swap(content, .staging, .trash)
            sync->>state: write(state.json, hash, sequence)
            sync-->>commands: Updated
        end
    end
```

Steps:

1. `commands::sync::sync_command` calls `schedule::cut_log` on `<root>/agent.log`
   before any other step. When the log is a regular file longer than 1 MiB
   (1,048,576 bytes), it cuts it in place to at most the last 256 KiB (262,144
   bytes), from the start of a line. A missing log, a symbolic link, a length at
   or under the cap, or any error leaves the file as it is, and the cut prints
   nothing and changes no exit code.
2. `commands::sync::sync_command` takes the shared lock on `<root>/.session.lock`
   through `lock::share` before the content step. `lock::share` creates the
   root directory and the lock file. `sync` tries the lock once, never waits,
   and ignores an error. Several `sync` runs can share the lock. The content
   step, `sync::sync`, also creates the root directory.
3. `sync::sync` restores content that a stopped run left in `.trash/`, through
   `sync::restore_stranded`. It acts only when `content/` is missing, `.trash/` is a
   directory, and the install lock is free at once. Step 8 tries again when it is not.
4. `sync::sync` reads the signed content release, with the three headers that
   `outbox::report_headers` builds: the platform, the installed hash or `none`, and the
   count of notes that wait. `remote::latest_release` checks
   the Ed25519 signature against `signature::CONTENT_KEYS`, and runs `config::validate_hash` on the
   hash from the signed payload, so an out-of-range value fails before it reaches a URL or a path.
5. `sync::sync` turns a failed request into `Unreachable` when `state.json` names
   a hash, `content/` is a directory, and `--force` was not given. With nothing installed, or with
   `--force`, the error is returned instead.
   A `410` answer with a removal order that this client trusts is no failure:
   `sync::sync` returns `Removal`, whatever is installed and whatever `--force`
   says, and `sync` removes nothing itself. [Removal order](#removal-order) describes the rest. An
   order that this client does not trust is a failed request like any other.
6. `sync::sync` returns `UpToDate` when the local hash matches, `content/` is a
   directory, and `--force` was not given. No archive is downloaded.
7. `sync::sync` applies the order rule of `sync::check_order` when
   the offered hash differs from the installed hash and `--force` was not given. The run fails when
   the installed release has a sequence and the offered one is not higher, or has none.
8. `sync::sync` takes the exclusive lock on `.lock`, and waits up to 30 seconds
   for another run to release it. When the lock is still held, `sync::sync`
   returns `Busy` if content is installed and `--force` was not given, and an error otherwise.
   With the lock held, `sync::restore_from_trash` renames `.trash/` to `content/` when
   `content/` is missing, because the run that held the lock may have been killed inside its swap.
   If that rename fails, `sync` returns the error and deletes nothing.
9. `sync::sync` reads `state.json` again, because the run that held the lock may
   have installed a release. It returns `UpToDate` when it installed this one, and
   applies the order rule again to the state as it stands now.
10. `sync::sync` picks the sequence to record. A reinstall of the installed hash
   keeps the higher of the installed and the offered sequence.
11. `sync::install` clears `.staging`, `.trash`, and `.download.zip` left by a run
    that failed between steps. It clears `.trash` only when `content/` exists.
12. `sync::install` streams the archive to `.download.zip`, stopping at 512 MiB.
13. `sync::install` compares the byte count and the SHA-256 against the signed
    release, before the extractor opens the file.
14. `sync::install` extracts to `.staging`. Rejected entries are counted, not fatal;
    the log line reads `Skipped N unsafe archive entries.`
15. `sync::install` swaps the directories.
16. `sync::clear_temporaries` removes the three temporary paths, on success and on
    failure alike. It keeps `.trash` while `content/` is missing.
17. `sync::install` writes `state.json` with the hash and the sequence, only after
    the swap succeeded. The install lock is released when `sync::sync` returns.
18. The shared lock on `.session.lock` stays held across the content step, the
    skills step, and the outbox steps. `commands::sync::sync_command` keeps the
    result of the content step. When it is `Removal`, it releases the lock and
    obeys the order, ending the run there. When it is `Updated` or
    `UpToDate`, `commands::sync::skills_step` refreshes the skill links before the
    outbox steps. `link::refresh_skills` changes nothing unless
    `link::bridge::hook_runs` finds the `SessionStart` hook of this root in
    `settings.json`. It then takes `.lock` without waiting, and changes nothing when
    another run holds it, because that run swaps the content and refreshes the links
    itself. Under the lock, `link::skills::prune_skills` removes each link into the
    content whose skill the content no longer ships, and `link::skills::link_skills`
    links each new skill. A user's own skill directory and a link to a
    place outside the content directory stay untouched. `commands::sync::skills_step`
    prints `Linked the skill <name>.` or `Unlinked the skill <name>.` for each change;
    `--quiet` hides those lines. A failure prints `notice: cannot link the skills: ...`,
    which `--quiet` also hides, and never changes the exit code. The step adds no
    run-log event and no report field. It does not run after a content step that
    failed, was `Busy`, or was `Unreachable`. `commands::sync::sync_command` then runs
    the outbox steps, which [Push](#push) describes. After those steps it releases
    the shared lock, writes the lines of this run to the run log, and sends the
    diagnostic report when one is due, which [Diagnostic report](#diagnostic-report)
    describes. Only then does it return a content error.
19. `commands::sync::sync_command` runs the software check unless `--no-update-check` was
    given.

### The swap and its rollback

`sync::swap`:

1. Rename `content/` to `.trash/`, when `content/` exists.
2. Rename `.staging/` to `content/`.
3. If step 2 fails and step 1 ran, rename `.trash/` back to `content/` and return the error.

A run that is killed between steps 1 and 2 leaves no `content/`, and so does a run whose rename in
step 3 fails too. `.trash/` then holds the only copy of the content, and no run deletes it while
`content/` is missing. The next `sync` renames it back, at its start or, when another run holds
the lock then, as soon as it holds the lock itself.

### Failure paths in sync

| Failure | Result |
|---|---|
| The server cannot be reached, and content is installed | Two `notice:` lines go to stderr and the exit code stays 0 |
| The server cannot be reached, and no content is installed | The run fails; nothing on disk changed |
| The content release fails the `CONTENT_KEYS` signature check, and content is installed (without `--force`) | Two `notice:` lines go to stderr, the exit code stays 0, and the installed content stays. The run log holds `content.unreachable` with cause `signature`. |
| The content release fails the `CONTENT_KEYS` signature check, with nothing installed or with `--force` | The run fails; nothing on disk changed |
| The server answers `410` with a removal order that this client does not trust, and content is installed | Two `notice:` lines go to stderr and the exit code stays 0. The run log holds the status `410` and the cause. |
| The server answers `410` with no removal order | The same as a server that cannot be reached |
| The response is not a signed envelope, and content is installed (without `--force`) | Two `notice:` lines go to stderr, the exit code stays 0, and the installed content stays |
| The response is not a signed envelope, with nothing installed or with `--force` | The run fails; nothing on disk changed |
| The hash is not 8 ASCII alphanumeric characters, and content is installed (without `--force`) | Two `notice:` lines go to stderr, the exit code stays 0, and the installed content stays, before any URL is built |
| The hash is not 8 ASCII alphanumeric characters, with nothing installed or with `--force` | The run fails before any URL is built; nothing on disk changed |
| The offered sequence is not higher than the installed one | The run fails; nothing on disk changed. `--force` installs it. |
| Another run holds the lock for 30 seconds, and content is installed | Two `notice:` lines go to stderr and the exit code stays 0 |
| Another run holds the lock for 30 seconds, and no content is installed | The run fails; nothing on disk changed |
| The download body exceeds 512 MiB or is empty | The partial file is deleted and the run fails |
| The archive size or SHA-256 differs from the signed release | The run fails; `content/` is untouched |
| The archive is not a zip | The run fails; `content/` is untouched |
| One entry expands past 256 MiB, or the archive past 1 GiB | The run fails; `content/` is untouched |
| The second rename fails | The previous `content/` is restored, then the run fails |
| `state.json` cannot be written | The content is installed, and the run fails with that stated |
| The software check fails, including on a bad signature | A `notice:` line goes to stderr and the exit code stays 0 |

## Push

`sync` runs these steps after the content step, and `push` runs the push alone.

```mermaid
sequenceDiagram
    participant commands
    participant outbox
    participant auth
    participant API
    participant disk as outbox/
    commands->>outbox: ensure_dir(config), mode 0700
    commands->>auth: received(config, sync)?
    alt this run received a sync token
        commands->>outbox: update_operator(config)
        outbox->>API: GET {base}/{whoami route}
        outbox->>outbox: write operator, or delete it on null
        commands->>outbox: push(config, log)
        outbox->>outbox: take .outbox.lock without waiting
        outbox->>disk: list the .md entries, check each one
        alt a note is ready
            outbox->>auth: bearer(config, outbox:write)
            loop each ready note, oldest first
                outbox->>API: POST {base}/{outbox route}/<name>
                outbox->>disk: move to sent/<YYYY-MM>/, or to rejected/, or stop
            end
            outbox->>disk: write push.json when a note was sent
        end
    end
```

Steps:

1. `commands::sync::outbox_steps` creates `outbox/` with mode `0700` through
   `outbox::ensure_dir`, because a Mac that linked before the outbox existed never
   runs `link` again.
2. `commands::sync::outbox_steps` stops the steps when this run received no `sync`
   token. The issuer then did not answer, and a further request would only wait.
3. `commands::sync::outbox_steps` asks `whoami`.
   `outbox::update_operator` writes a name
   that matches the operator rule to `operator`, and deletes the file on `null`. A failure prints a
   notice and leaves the file.
4. `commands::sync::outbox_steps` runs the push.
   `outbox::push` takes
   `.outbox.lock` without waiting, and a run that finds it held sends nothing.
5. `outbox::push` checks each `.md` entry through
   `outbox::push::check`. A symbolic link, and anything that is not a regular file,
   is refused there; a file that changed in the last 60 seconds waits. Then the
   name rule, the 64 KiB cap, and the frontmatter rules apply, and
   `outbox::push::read_capped` leaves a file to wait when the opened handle is not
   the file that was checked or when its length or modification time changes during
   the read. A refused file moves to `rejected/` through `outbox::push::reject`,
   beside its reason; a file that cannot be moved records the first error and lets
   the other notes go on. Each refusal also names its rule as one word of
   `outbox::Rule`, which is all that the run log keeps of it.
6. `outbox::push` returns when no note is ready, before any request.
7. `outbox::push` asks for an `outbox:write` token. `auth::TokenError::InvalidScope`,
   which callers test through `auth::AuthError::is_invalid_scope`, stops the run with
   a notice, and every note stays.
8. `outbox::push` orders the notes oldest first, and sends each one through
   `remote::post_note`, which follows no redirect.
9. `outbox::push::received_month` reads the month from `received_at`. A `201` or a
   `200` without a month does not prove that the server holds the note, so the
   note stays and the run stops with the cause `other`. For any other `201` or
   `200`, and for a `400` or a `413`, `outbox::push::apply_answer` checks through
   `outbox::push::at_path_now` that the path still holds the exact regular file
   that was sent. If the file changed while it was sent, it stays in `outbox/` and
   counts as settling; if it is gone, the run goes on. Otherwise, a `201` or a
   `200` moves the note to `sent/<YYYY-MM>/`, and a `400` or a `413` moves it to
   `rejected/`. A file that cannot be moved records the first error and lets the
   other notes go on. Every other answer, and a failure to reach the server, keeps
   the note and stops the run.
10. `outbox::push::move_unique` adds `-2`, `-3`, and so on to a name that is taken.
11. `outbox::push` writes `push.json` when the run moved at least one sent note,
    even if another file could not be moved. The lock is released when `push`
    returns.

Under `sync`, each failure of these steps prints one `notice:` line, which `--quiet` hides, and the
exit code stays as the content step decided. `push` alone exits 1 at
`commands::push::push` when a note had to stay.

## Diagnostic report

`sync` runs these steps after the outbox steps. `push`, `self-update`, `link`, and `unlink` run
steps 1 and 2 alone: they write their lines, and send nothing.

```mermaid
sequenceDiagram
    participant commands
    participant diagnostics
    participant disk as root directory
    participant auth
    participant API
    commands->>diagnostics: Run::content, Run::operator, Run::pushed
    commands->>diagnostics: Run::save(config)
    diagnostics->>disk: append the lines to diagnostics.jsonl, cut it past 256 KiB
    commands->>diagnostics: send(config)
    alt no sync token, or the interval has not passed, or the lock is held
        diagnostics-->>commands: NoToken, NotDue, or Busy
    else
        diagnostics->>disk: read diagnostics.jsonl, parse and check each line
        diagnostics->>disk: read the state: state.json, outbox/, push.json, ~/.claude
        diagnostics->>auth: bearer(config, sync), from the cache
        diagnostics->>API: POST {base}/{diagnostics route}
        diagnostics->>disk: write diagnostics.json
        diagnostics-->>commands: Stored or Failed
    end
```

Steps:

1. Each step of a command gives its result to a `Run`. `Run::content` turns the
   content step into one line, and `Run::pushed` turns the push into one line for the
   notes sent, one for each rule that a note broke, one for the notes that wait, and
   one for a stop. A failure enters a line as the word that `cause::of` reads from the type
   of the error, never as the text that `cause::chain` writes for a person.
2. `commands::sync::diagnostics_step` saves the run.
   `diagnostics::run_log::append` refuses a log that is not a regular file, and appends
   the lines in one write. `diagnostics::run_log::cut` cuts a log of more than 256 KiB
   to its newest 128 KiB, at the start of a line.
3. `diagnostics::send` stops
   when this run received no `sync` token: the issuer did not answer, so no request is made.
4. `diagnostics::send`
   stops when the last try is younger than 30 minutes. A `link` or an `unlink` that worked cuts
   that wait to 90 seconds through `diagnostics::make_due`,
   so a `sync` soon after it reports what it changed.
5. `diagnostics::send`
   takes `.diagnostics.lock` without waiting. A run that finds it held sends nothing.
6. `diagnostics::run_log::read_log` reads the run log, refuses a symbolic link and
   anything that is not a regular file, keeps a line only when it parses as an
   event, and `Event::is_valid` checks every value of it.
7. `diagnostics::run_log::unsent` takes the lines after the last one that the server
   holds, the oldest first, and 200 at most.
8. `diagnostics::state::state` reads the state from local files. `link::bridge` reads
   which pieces of the bridge are in `~/.claude`, and changes nothing there.
   `outbox::ignored_count` counts the entries in the outbox that
   push does not read as a note, such as a file with another ending than `.md`, or a folder.
9. `diagnostics::report::render` writes the report from those values, and takes fewer
   lines until it fits in 64 KiB.
10. `diagnostics::send`
    sends it through `remote::post_diagnostics`, with the `sync`
    token of the run and 10 seconds in all.
11. On a `2xx` answer, `diagnostics::send`
    records the newest line that the server holds. On every other answer, and on no answer, the
    lines stay for the next report.
    `diagnostics::send` writes
    `diagnostics.json` in both cases, so the next try waits 30 minutes too.

No step here prints a failure or returns one. `sync` prints one line when the server stored the
report, which `--quiet` hides, and its exit code stays as the content step decided.

## Self-update

```mermaid
sequenceDiagram
    participant commands
    participant selfupdate
    participant remote
    participant API
    participant signature
    participant staged as staged binary
    participant link
    commands->>selfupdate: check(config)
    selfupdate->>remote: fetch_text(the software manifest route)
    remote->>API: GET {base}/{software manifest route}
    API-->>selfupdate: {"payload": "...", "signature": "..."}
    selfupdate->>signature: verify(payload, signature)
    selfupdate->>selfupdate: parse payload, validate version, pick platform key
    commands->>selfupdate: apply(config, version, build)
    selfupdate->>selfupdate: check the sha256, take .update.lock
    selfupdate->>selfupdate: binary_url(version, platform) from the base URL
    selfupdate->>selfupdate: remove leftovers, check_writable(install directory)
    selfupdate->>remote: download(the derived URL, .brainmaker-update-<pid>)
    selfupdate->>selfupdate: sha256_of(staged) == manifest sha256
    selfupdate->>staged: run --version
    staged-->>selfupdate: brainmaker <latest>
    selfupdate->>selfupdate: swap(exe, staged, .brainmaker-old on Windows only)
    selfupdate->>link: copy_program(exe, <root>/bin/brainmaker)
```

Steps:

1. `selfupdate::check` reads the envelope, stopping at 1 MiB.
2. `selfupdate::check` checks the Ed25519 signature over the `payload`
   bytes, against the keys in `signature::PUBLIC_KEYS`. A manifest that no key accepts stops here,
   so nothing below ever sees it. A build with no key stops here too.
3. `selfupdate::check` parses the verified `payload` into the manifest.
4. `selfupdate::check` rejects a version string that is empty, longer than
   64 characters, or holds a character outside `[A-Za-z0-9.+-]`.
5. `selfupdate::check` returns `UpToDate` when the manifest version is not
   newer. `--force` then reinstalls the same version, if the manifest has a build for this
   platform. A replayed older manifest therefore installs nothing, even with a valid signature.
   Without `--force` and `--check`, `selfupdate::repair_installed_copy` then looks at
   `<root>/bin/brainmaker`, and step 17 states when it replaces that copy.
6. `selfupdate::check` looks up `<os>-<arch>`, for example `darwin-arm64`.
   A missing key yields `NewerElsewhere`, whose error names the keys that are present.
7. `selfupdate::apply` rejects a checksum that is not 64 hexadecimal
   characters.
8. `selfupdate::apply` takes the exclusive lock on `.update.lock` under the
   root, and waits up to 30 seconds. A lock that is still held fails the run.
9. `selfupdate::apply` derives the download URL from the base URL and
   `BRAINMAKER_SOFTWARE_BINARY_PATH`, filling in `{version}`, `{platform}`, and `{ext}`. The
   manifest names no URL, so it cannot move the download to another host.
10. `selfupdate::apply` removes every `.brainmaker-update-*` and
    `.brainmaker-probe-*` file in the install directory. A stopped update left them, and the lock
    means no other update owns them.
11. `selfupdate::apply` writes a probe file in the install directory, so a
    permission problem fails in about a second rather than after a large download.
12. `selfupdate::apply` downloads to `.brainmaker-update-<pid>`, stopping at
    128 MiB.
13. `selfupdate::apply` compares the streamed SHA-256 with the manifest.
14. `selfupdate::apply` runs the staged file with `--version`, and
    `selfupdate::reports_version` requires the trimmed output to be exactly
    `brainmaker <version>`. This catches a build for the wrong architecture and a manifest that
    points at the wrong file.
15. `selfupdate::swap` puts the staged file in place. On Unix it is one rename over the running
    binary, so a run that is killed here leaves either the old program or the new one. A running
    process keeps its open image, so the swap is safe while `brainmaker` runs. Windows cannot
    rename a file over a running program. There, `swap` renames the running binary to
    `.brainmaker-old.exe`, then renames the staged file into place, and a failure on the second
    rename restores the old binary. A run that is killed between the two leaves no program at its
    path.
16. `selfupdate::apply` removes the staged file on failure. `selfupdate::drop_backup` removes the
    backup only when a program is in place, because the backup is the last copy otherwise. Windows
    refuses to delete a program that runs, so the backup stays there until the next update.
17. `selfupdate::apply` replaces `<root>/bin/brainmaker` as well, when that
    file exists and is not the file that ran. `link::same_file` decides that by canonical
    path. The `SessionStart` hook runs that copy, so an update that skipped it would leave every
    session on the old version. This step can fail after the swap, and a person can start a newer
    download without `link`. So a run that step 5 ends repairs such a copy, under three
    conditions: the running program has the SHA-256 that the signed manifest names for this
    platform, the copy has another SHA-256, and the copy does not report a newer version. A copy
    that does not run counts as damaged and is replaced. The repair takes the lock of step 8 and
    checks the conditions again under it. A repair that fails makes the run fail.

`--check` stops after step 6 and installs nothing.

## Link and the hourly agent

```mermaid
sequenceDiagram
    participant main
    participant link
    participant auth
    participant schedule
    participant launchd
    main->>schedule: Agents::resolve(--agent-dir, --claude-dir given)
    main->>link: link(config, claude, agents, log)
    link->>auth: grants(outbox:read), then grants(outbox:write) when read is granted
    alt reads the outbox and cannot send notes: the admin
        link->>link: copy the program, quote the command prefix
        link->>link: remove any skill link, hook entry, and block
        link->>schedule: install(agents, prefix, root, UpdateOnly, log)
    else every other credential, or none
        link->>link: link skills, copy the program, quote the command prefix
        link->>link: write the hook and the block, each through a rename
        link->>schedule: install(agents, prefix, root, UpdateAndSync, log)
    end
    alt the property list is unchanged
        schedule-->>link: false
    else
        schedule->>schedule: write the property list
        schedule->>launchd: bootout, then bootstrap, when it loads
        schedule-->>link: true
    end
    launchd->>launchd: each hour and at login, self-update, then sync on an operator's Mac
```

Steps:

1. `main::run` resolves the agent location through
   `Agents::resolve`. `--agent-dir` names a directory that is never loaded.
   Without it, `Agents::resolve` returns no agent on a system other than
   macOS, or when `--claude-dir` was given.
2. `link::link` asks for the role before it writes anything.
   `link::collects_without_sending` asks `auth::grants` for `outbox:read` and, only
   when the issuer grants it, for `outbox:write`. `invalid_scope` counts as not granted, and a run
   with no credential grants neither. Any other failure stops the run with nothing written.
3. For a credential that reads the outbox and cannot send notes,
   `link::link` copies the program, and `link::link_admin` runs the admin's install:
   it removes the skill links into the content, the hook entries, and the block;
   installs the agent that runs `self-update` alone; and prints the
   `admin pull-outbox` command. The run needs no content directory and makes no
   outbox. Steps 4 to 8 do not run.
4. Every other credential goes on here. `link::link` fails when the content
   directory does not exist yet, and creates `outbox/` with mode `0700`.
5. `link::link` links the skills and copies the program under the root.
6. `link::link` builds the command prefix. `link::program::shell_quote`
   writes each path as one double-quoted shell word, puts a backslash before `$`, the backtick,
   `"`, and `\`, and refuses a path that holds a control character.
7. `link::link` writes the hook into `settings.json` and the block into
   `CLAUDE.md`. A file that exists but cannot
   be read as text fails the run and stays as it is. A `CLAUDE.md` whose markers are not one start
   followed by one end fails the run too. `link::files::write_atomic` writes each file through
   a temporary file and a rename, keeps the mode of an existing file, and keeps a symbolic link as
   a link.
8. `link::link` installs the agent with the same command prefix the hook runs.
9. `schedule::install` returns with nothing changed when the property list
   already holds the same text.
10. `schedule::install` writes the property list, unloads an earlier copy, and loads
    the new one. A load failure prints a `notice:` line, and `link` still exits 0.
11. launchd then runs `/bin/sh -c` with the script that
    `schedule::render` renders: `self-update --quiet`, then
    `sync --quiet --no-update-check`, joined by `;`, with the output in `<root>/agent.log`. The
    admin's agent runs `self-update --quiet` alone (`schedule::render`).

`unlink` runs the same resolve step, then `link::remove_bridge`, which unloads and removes the
agent before it removes the skill links, the hook entries, and the block. It removes each hook
entry that ends with `# brainmaker-link`, so a command of yours in the same group stays.

## Uninstall

```mermaid
sequenceDiagram
    participant commands
    participant uninstall
    participant link
    participant disk as root directory
    commands->>commands: ask the question, unless --yes
    commands->>uninstall: uninstall(layout, claude, agents, MustGo, Keep, log)
    alt the root exists and holds neither mark
        uninstall-->>commands: Report, unrecognised
    else
        uninstall->>link: remove_bridge(content, claude, agents)
        uninstall->>disk: remove content, temporaries, lock files, the program copy
        uninstall->>disk: remove state.json and config.enc
        uninstall->>disk: remove bin, confidential, the root, when empty
        uninstall-->>commands: Report
    end
```

Steps:

1. `main::run` sends `uninstall` down its own path before `Config::load`, so no
   setting is read and no provisioning file is imported.
2. `commands::uninstall::uninstall` fails when stdin is not a terminal and `--yes` was not
   given. Otherwise the question prints past `--quiet`, and any answer but `y` or `yes` exits 0
   with `Nothing was removed.`
3. `uninstall::uninstall` stops the run with nothing changed when the root
   exists and holds neither a parsable `state.json` nor a sealed `confidential/config.enc`.
4. `uninstall::uninstall` resolves the running program before any file goes,
   so it can later say whether that program was the copy under the root.
5. `uninstall::uninstall` removes the bridge through `link::remove_bridge`, the
   code that `unlink` runs. The LaunchAgent goes first, before the program copy it runs.
6. `uninstall::remove_root` lists `content/`, `.staging/`, `.trash/`,
   `.download.zip`, `.lock`, `.session.lock`, `.update.lock`, `.outbox.lock`,
   `.admin.lock`, `.diagnostics.lock`, `agent.log`, `operator`, `push.json`,
   `diagnostics.jsonl`, and `diagnostics.json` with their
   temporary files, the program copy and every
   `bin/.brainmaker*` file, then the two temporary files and the two marks, in that order.
   `outbox/` is not in the list. Before the list, `uninstall::remove_root` counts
   the notes in `outbox/` that were never sent. Only a removal order adds `outbox/` to the list,
   at `uninstall::remove_root`.
7. `uninstall::remove_root` removes each path that exists. A symbolic link goes
   without its target. On Windows, a program copy that is running now yields a `notice:` line
   instead of an error. A path that another run removed first is no error
   (`uninstall::remove`). Then `uninstall::remove_root` says
   how many notes were never sent, and whether they stay.
8. `uninstall::remove_empty_dirs` removes `bin/`, `confidential/`, and the root when
   each one is empty, and names what the root still holds otherwise.
9. `uninstall::uninstall` prints the path of the program that ran, unless it
   was the copy under the root, and asks you to restart any open Claude session when
   the hook was removed.

A removal that fails part-way returns the error, and the run exits 1. That includes a piece of the
bridge that cannot be changed, such as a damaged block in `CLAUDE.md`: the run then stops in step 5,
before it touches the root, because the person can repair the file and run the command again. Only
a [removal order](#removal-order) goes past such a piece. The marks go last, so the
next run still recognises the root and removes the rest. `uninstall` takes no lock, so do not run
it while a `sync` or a `self-update` runs.

## Removal order

The administrator signs a removal order for one client and stores it on the server, with
`admin retire`. The next `sync` of that client receives it in place of a release.

### The admin retires a person

```mermaid
sequenceDiagram
    participant commands
    participant admin
    participant removal
    participant API
    commands->>admin: retire_plan(config, selector)
    admin->>API: GET {base}/{admin clients route}
    admin->>API: GET {base}/{admin clients route}/<client_id>/removal, for each retired client
    admin-->>commands: the clients that get an order, and the ones that hold one
    commands->>removal: Signer::load(key file)
    removal->>removal: sign a probe, check it against REMOVAL_KEYS
    commands->>commands: ask the question, unless --yes
    commands->>admin: retire(config, signer, targets, outbox, log)
    loop each client
        admin->>removal: order(client ID, outbox)
        admin->>API: PUT {base}/{admin clients route}/<client_id>/removal
        API-->>admin: the removal, as the server stored it
    end
```

Steps:

1. `commands::admin::admin_retire` takes the operator, or the client ID of `--client`,
   and asks for the plan. `admin::retire_plan` reads the fleet view through
   `admin::fleet::selected`, which fails when it names no client for the selector.
2. For a retired client alone, `admin::retire_plan` reads the removal that the server
   holds, including whether it keeps or removes the outbox. A client that holds an order
   gets no second one, and `commands::admin::admin_retire` prints when the order was
   stored and whether it keeps or removes the outbox. With no target left, the run returns
   `CommandError::OutboxStays` (exit 1) when `--remove-outbox` was given and a stored order
   keeps the outbox, and otherwise prints `Nothing to store.` and exits 0.
3. `commands::admin::admin_retire` loads the removal key, before the question, from
   `--key` or from `removal-signing.key` under the root. `Signer::load` reads the file as
   a PKCS#8 Ed25519 key in hexadecimal, and stops the run when `REMOVAL_KEYS` of this
   build does not hold the key.
4. `commands::admin::admin_retire` prints the question that `admin::retire_question`
   builds: each client with its last sync, its version, and its platform, and what goes.
   With no terminal on stdin and no `--yes`, the run fails before it. Any answer but `y` or
   `yes` prints `Nothing was stored.` and exits 0.
5. `commands::admin::admin_retire` runs `admin::retire`. For each client,
   `Signer::order` signs an order with the time now, and
   `admin::retire` sends it with the `outbox:read` token, through
   `remote::put_admin`.
6. `admin::retire` parses the answer as the removal of that client, with the
   checks that `admin diagnose` applies, and fails when it holds no order. The run stops at the
   first client that the server refuses. The orders before it are stored, and the next run finds
   them in step 2. After storing every target, `commands::admin::admin_retire` logs the lines
   of `RetirePlan::closing_lines`: one for each target whose last sync named a version older
   than `0.1.10` (`FIRST_VERSION_WITH_REMOVAL`), saying that it keeps its content until it
   updates and obeys at the first sync after that; then `Each client removes brainmaker at its
   next sync. Read where each removal stands with admin diagnose.` when at least one target is
   not too old, or `Read where each removal stands with admin diagnose.` alone when every
   target is too old. If `--remove-outbox` was given and any already-ordered client keeps its
   outbox, `commands::admin::admin_retire` returns `CommandError::OutboxStays` and exits 1.

### The client obeys

```mermaid
sequenceDiagram
    participant commands
    participant sync
    participant remote
    participant removal
    participant API
    participant uninstall
    commands->>sync: sync(config, force, log)
    sync->>remote: latest_release(config, report headers)
    remote->>API: GET {base}/{latest hash route}
    API-->>remote: 410, {"error": "...", "removal": {"payload": "...", "signature": "..."}}
    remote->>removal: read(config, envelope)
    alt the signature, the shape, or the client ID fails
        removal-->>remote: error, with status 410
        remote-->>sync: error
        sync-->>commands: Unreachable, or the error
    else
        removal-->>remote: Order
        remote-->>sync: Latest::Removal
        sync-->>commands: Removal
        commands->>removal: obey(config, order, log)
        removal->>removal: wait for the install lock, then release it
        removal->>uninstall: uninstall(layout, claude, no agent, MayStay, Keep or Remove, log)
        removal->>API: POST {base}/{diagnostics route}/removal
        removal->>removal: on a Mac, delete the list of the hourly agent, then unload the agent
        removal-->>commands: Removed
    end
```

Steps:

1. `remote::latest_release` takes a `410` answer to the content check apart from every
   other status, and reads its body once. It looks for a `removal` object in it. With
   none, the answer is an error like any other status.
2. `removal::read` checks the signature over the payload bytes against
   `signature::REMOVAL_KEYS`, before anything parses the payload. `cause::of` reads such
   a failure as the cause `signature` and the status `410`.
3. `removal::read` parses the payload into a type that refuses a field it does not
   know, refuses any order but `remove`, and compares the signed client ID with the
   identifier of this client. `cause::of` reads each of these failures as the cause `other`
   and the status `410`.
4. An order that fails a check is a failed content check. Steps 5 to 19 of [Sync](#sync) then run
   as for a server that cannot be reached, and the run log gets the line `content.unreachable`
   with the status and the cause.
5. `sync::sync` returns the order that passed, and
   `commands::sync::sync_command` hands it to `commands::sync::remove_on_order`.
   No outbox step and no diagnostic report runs after it.
   `commands::sync::remove_on_order` prints that the administrator ordered the
   removal, past `--quiet`.
6. `removal::obey` takes the Claude directory and the agent location: the
   default ones, as `uninstall` takes them with no `--claude-dir`.
7. `removal::obey` waits up to 30 seconds for the install lock, so that a run
   that installs content ends first, and releases it at once, because `.lock` is one of the files
   that go. When the lock stays held, the run removes nothing and returns `Waiting`. The hook and
   the agent are still there, so the next `sync` obeys.
8. `removal::obey` runs the steps of [Uninstall](#uninstall) from step 3, with
   no question, and with no agent location: the hourly agent stays for step 11. The order says
   whether `outbox/` joins the list of step 6. In place of `link::remove_bridge`, it runs
   `link::remove_bridge_pieces`: a piece of the bridge that cannot be changed stays as it is, and
   the pieces after it and everything under the root still go.
9. `removal::obey` sends the removal report through
   `removal::send`: the outcome, whether the root stays, and the count of
   notes that were never sent. It goes only when the run received a `sync` token, with that token,
   to `remote::post_removal_report`. Nothing reads the answer.
10. `removal::obey` returns an error when the removal stopped part-way, after
    the report said `failed`. The word means that a path under the root could not be removed, or
    that the root carries no mark; a piece of the bridge that stayed is no failure. The hourly agent of a Mac is then still there, and its next run
    tries again.
11. Last of all, `removal::obey` removes the hourly agent of a Mac through
    `schedule::remove_from_within`. The property list goes first, so no later login loads
    the agent again, and then the agent is unloaded by its label. The order is the
    reverse of `unlink`, and it comes after the report, for one reason: the hourly agent is the
    usual caller of this `sync`, and launchd stops the processes of a job when it unloads the
    job. Nothing is left to do when that happens.
12. `commands::sync::remove_on_order` prints that brainmaker is removed, and what stays, past
    `--quiet`: each piece of the bridge that could not go, the root, and the unsent notes.
    A run that its own agent started can end in step 11, before these lines.

Failure paths:

| Failure | Result |
|---|---|
| No removal key signed the order, or the build holds no removal key | The content stays, and the exit code stays 0. The run log names the cause `signature`. |
| The order names another client, or holds a field or an order that this build does not know | The content stays, and the exit code stays 0. The run log names the cause `other`. |
| Another run holds the install lock for 30 seconds | Nothing is removed, and the exit code is 0. The next `sync` obeys. |
| The root carries no mark of brainmaker | Nothing is removed, the report says `failed`, and the run exits 1 |
| A piece of the bridge cannot be changed, such as a damaged block in `CLAUDE.md` | The piece stays as it is, everything else goes, the report says `removed`, and the exit code is 0. `sync` prints the reason, which names the file. A hook that stays names a program that is gone. |
| A path under the root cannot be removed | The run stops there, the report says `failed`, and the run exits 1. The hook can be gone by then. On a Mac the hourly agent stays, and its next run tries again while the program copy is there. Elsewhere nothing runs `sync` again. |
| The property list of the hourly agent cannot be removed | A `notice:` line. The removal is done and reported, and the agent then fails each hour on a program that is gone. |
| The removal report cannot be sent | Nothing changes: the removal is done, and the exit code is 0 |
| The home directory is unknown | Nothing is removed, and the run exits 1 |

## Admin commands

The admin runs these on an install like everyone else's, which `link` left unconnected to Claude;
see [Link and the hourly agent](#link-and-the-hourly-agent). Each one loads the settings as every
other command does, then asks for a token with the scope `outbox:read`.

```mermaid
sequenceDiagram
    participant commands
    participant admin
    participant auth
    participant API
    participant dir as DIR
    commands->>admin: pull_outbox(config, DIR, log)
    admin->>admin: DIR is a directory, take .admin.lock
    loop until a page is empty, repeats only acked notes, brings nothing to disk with no larger page to try, or 1000 notes
        admin->>auth: bearer(config, outbox:read)
        admin->>API: GET {base}/{admin outbox route}?limit=N (100 first, up to 200 or half when too large)
        loop each note not already acked in this run
            admin->>admin: check again, compare the SHA-256, stamp author and review_flags
            admin->>dir: temporary file, then hard link to <date>-<operator>-<name>
        end
        admin->>dir: flush DIR (Unix)
        admin->>API: POST {base}/{admin outbox route}/ack, the notes on disk
    end
```

Steps of `admin pull-outbox`:

1. `commands::admin::admin_pull_outbox` runs the command with the directory that the
   parser took.
2. `admin::pull_outbox` refuses a directory that does not exist, before any request,
   so a wrong working directory writes nothing.
3. `admin::pull_outbox` takes `.admin.lock` without waiting, and then removes the temporary
   files that a stopped run left in the directory.
4. `admin::pull_outbox` reads one page: it starts at 100 notes, asks for 100 plus the
   notes that failed and still wait up to 200, and halves the size when the body is past
   8 MiB, keeping the smaller size for the rest of the run. `impl From<RemoteError> for
   AdminError` in `src/admin.rs` turns a refused scope into `AdminError::NoReadScope`.
5. `admin::pull_outbox::place` checks the operator, the client ID, the name, `received_at`,
   the kind, the domain, the flags, and the size again, and compares the SHA-256 of
   the text with the one the server stored.
6. `admin::pull_outbox::place` takes the date from `received_at`, and sets `author` and
   `review_flags` through `admin::pull_outbox::stamp`.
7. `admin::pull_outbox::write_new` writes a flushed temporary file and hard-links it. A
   name that holds the same bytes counts as written, and a name that holds other bytes
   gets a number.
8. `admin::pull_outbox` flushes `DIR` on Unix so the new file names reach the disk before
   any acknowledgement, then acknowledges the notes of the page that are on disk. It skips
   notes already acknowledged in this run and stops the loop on an empty page, on a page
   that brings no note to disk when the page was not full or could not grow, after 1000
   notes (logging that more can wait), or with `AdminError::OfferedAgain` when a non-empty
   page holds only notes this run already acknowledged. When a full page brings no note to
   disk and a larger page is possible, it asks once with the larger page and stops if that
   brings no note to disk.
9. A note that could not be written stays unacknowledged, and the command exits 1. When 200
   or more notes at the head of the list all fail, or when a full page of the smaller size
   brings no note to disk, `admin::pull_outbox` logs that they hide the notes behind them.

`admin status` reads the fleet view through `admin::fleet`, which parses the JSON
shape and then checks its values through `admin::fleet::check_fleet`, and builds the
admin's shape at `admin::team_state`. `admin syncs` resolves an operator to its clients through the
same view, reads each client's log, and merges the rows newest first at
`admin::syncs`, by the instant that each time names
(`admin::rules::instant`).

Steps of `admin diagnose`:

1. `commands::admin::admin_diagnose` runs the command with the operator, or with
   the client of `--client`, and with a printed limit of 20 run log lines unless `--limit`
   names another number.
2. `admin::diagnose`
   reads the fleet view, and keeps the clients of the operator, or the one client. The view gives
   what the server saw of each one: the last sync, the version in its `User-Agent`, and the notes
   that the server holds.
3. `admin::diagnose`
   reads the diagnostics of each client, always asking the server for 1000 lines
   (`FINDING_LINES`). A `404` gets the hint of `admin::diagnose::with_route_hint`: a
   server older than this route answers `404` too.
4. The body parses into types that refuse a field or a word they do not know.
   `admin::diagnose::check_diagnostics`
   then checks that the answer is for the client that was asked for, and checks each time, each
   version, and each content hash.
5. For a retired client alone, `admin::diagnose` reads what the server holds
   about its removal, through `admin::removal_view::removal_of`. A `404` there reads as no
   order: a server older than this route answers `404` too.
6. `admin::findings::findings`
   computes each cause from the report and all returned run log lines: a client that stopped
   syncing, a client too old for push, a missing hook or one whose state could not be read,
   notes that broke a rule, notes that wait, entries in the outbox that are not notes, and an
   outbox that never held a note. For a client with a removal order,
   `admin::findings::removal_finding` says where the removal stands, and it is the one finding
   after the retirement. `admin::diagnose` then truncates `events` to the caller's `--limit` for
   output.
7. `admin::diagnosis_lines`
   builds the lines that `commands::admin::admin_diagnose` prints. With `--json`,
   `commands::admin::admin_diagnose` prints the same values as JSON.

The command asks no client for anything. Each client sent its report with its own `sync`.
