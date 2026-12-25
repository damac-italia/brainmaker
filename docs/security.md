+++
title = "Security"
kind = "reference"
aliases = ["security", "trust-model", "threat-model", "size-caps", "dependency-policy"]
verified = 2026-12-25
related = ["INDEX.md", "architecture.md", "server-api.md", "releasing.md", "man/brainmaker.md", "man/brainmaker-sign.md", "man/brainmaker.env.md", "adr/0001-no-compiled-endpoints-and-tls-base-urls.md", "adr/0002-signed-envelopes-and-disjoint-key-lists.md", "adr/0003-machine-bound-sealed-configuration-store.md", "adr/0008-signed-content-archives-and-monotonic-sequence.md", "adr/0017-signed-removal-order.md", "adr/0018-minimal-dependency-set-and-arch-crate-deviation.md"]
+++

# Security

`brainmaker` runs as an unprivileged user, downloads content and binaries from
one HTTP host, and writes them into the user's home directory. This document
states the trust model, the controls that exist, the input size caps, the
dependency policy, and how to report a vulnerability.

## Trust model

| Party | Trusted for |
|---|---|
| The holder of the manifest signing key | Which binary `brainmaker` installs over itself |
| The holder of the content signing key | Which archive lands in `content/`, and so what runs at every session start |
| The holder of the removal signing key | Which client removes `brainmaker` from its machine, and whether the outbox there goes too. Nothing else: the key signs no content and no software. |
| The administrator who issues the provisioning file | The endpoints and the client credentials |
| The employee who runs the binary | Nothing beyond their own account; they already hold the binary |
| The server | Which operator a credential belongs to, and so the name on each note. The client never names it. The server also receives and stores the diagnostic report. It is not trusted to ask for one: no answer of the server makes the client send, read, or run anything. The server also carries a removal order to its client. It is not trusted to write one: an order that no removal key signed, or that names another client, is refused. The server can keep an order from a client, as it can keep a content release from one. |
| The admin's copy | Collecting the notes, reading what each client reports about itself, and storing a removal order, which retires its client on the server. It is an install like every other, in `~/.brainmaker`, and its issuer client holds `sync` and `outbox:read`, never `publish`. `link` connects nothing to Claude for a credential that reads the outbox and cannot send notes. The admin commands grant nothing by themselves: the server decides what the token may read. |

Three separate Ed25519 trust anchors guard the three inbound decision paths
(see [ADR-0002](adr/0002-signed-envelopes-and-disjoint-key-lists.md)).

The software path is anchored on an Ed25519 signature over the exact manifest
bytes served on the wire. `brainmaker` checks that signature against
`signature::PUBLIC_KEYS` compiled into the binary before it parses anything.
The API host, any CDN in front of it, and the storage bucket behind it are
therefore not trusted for the software path: a manifest they alter fails the
check. The SHA-256 inside the signed manifest carries that trust to the binary,
because an attacker who cannot forge the manifest cannot choose the checksum
either. A replayed older manifest installs nothing, because `version::is_newer`
requires a strictly greater numeric core.

The content path is anchored the same way on a separate key list.
`content/latest` returns an envelope whose `payload` carries the hash, the
size, the SHA-256, and a sequence, and `signature::CONTENT_KEYS` verifies it
before anything is parsed. The API host is therefore not trusted for content
either. Because a signature proves who made a release and not when,
`brainmaker-sign` writes the time of signing into `sequence`, and the client
refuses a release whose sequence is not higher than the installed one (see
[ADR-0008](adr/0008-signed-content-archives-and-monotonic-sequence.md)). A
replayed older content release installs nothing, just as a replayed older
manifest installs nothing.

The removal path is the third anchor. A removal order uses the same envelope
shape, and `signature::REMOVAL_KEYS` verifies it before anything is parsed. The
API host is not trusted for removal either: it carries the order and cannot
write one. See [The removal order](#the-removal-order) for the full check list.

The three key lists are disjoint, and a unit test fails the build if a key
appears in two. No anchor is TLS. TLS still runs and protects credentials in
transit, but a host that serves altered bytes is caught by signature
verification rather than by transport security.

### What the sealed store protects, and what it does not

The file key for `config.enc` is derived with HKDF-SHA256 from a secret
compiled into the binary at build time and an identifier of the machine (see
[ADR-0003](adr/0003-machine-bound-sealed-configuration-store.md)). That
combination provides three guarantees:

- A copy of `config.enc` taken from a backup, a cloud-sync folder, or a stolen
  disk does not decrypt on another machine, even with the binary.
- A reader who holds the file without the binary learns nothing.
- A `grep` over the home directory finds no URL and no credential.

The identifier is the platform UUID on macOS (read through `/usr/sbin/ioreg`),
`/etc/machine-id` on Linux (falling back to `/var/lib/dbus/machine-id`), and
`MachineGuid` on Windows (read through `%SystemRoot%\System32\reg.exe`). Both
external programs are called by full path, so a program of the same name
earlier on `PATH` never answers. When the system provides no identifier, which
is usual in a container, the key falls back to the home directory path and the
first guarantee no longer holds: the copy opens on any machine with the same
binary and account path. When the home directory is unknown too, the key falls
back to a constant and the copy opens on any machine with the same binary.
`brainmaker status` prints the source on its `binding` line as
`machine identifier`, `home directory path (weak)`, or `none (weak)`, and an
import on a weak binding prints a warning.

The sealed store hides nothing from the employee who runs the binary. They hold
the binary, so they hold the compiled-in secret, and they run on the bound
machine. Anyone who receives the distribution zip can recover the endpoints and
the client credentials. Treat all four values as known to every employee who
receives the distribution. Issue one client identifier per person where
possible, and revoke that client on the server when someone leaves. Revoking
the client stops the next token request; an already-issued token stays valid
for the rest of its lifetime, which the server sets to 10 minutes.

## Trust boundaries

| Boundary | Untrusted input | Control |
|---|---|---|
| Content API to disk | The content release | Ed25519 signature over the served bytes, checked before parsing; hash, size, SHA-256, and sequence are taken from the signed payload, and sequence must be higher than the installed one unless `--force` is given |
| Content API to disk | The hash string | Exactly 8 ASCII alphanumeric characters, checked before it enters a URL or a path |
| Content API to disk | The zip archive | Path containment, symbolic-link rejection, permission stripping, size caps |
| Software API to the binary | The manifest | Ed25519 signature over the served bytes, checked before parsing; then version character set and length, platform key lookup, and checksum format. The manifest names no URL, so it cannot direct a download. |
| Software API to the binary | The replacement binary | SHA-256 match, then a `--version` run whose output must be exactly `brainmaker <version>`, before the swap |
| Provisioning file to the store | `KEY=VALUE` text | Size cap, key character set, TLS rule on both URLs, all-or-none credential check, character rule on both credential values, route rule on all ten routes. All run before the store is written, so a file that fails leaves the previous store and the file in place. |
| Disk to the network | The notes in `outbox/` | Regular file only, read with `symlink_metadata`, never through a symbolic link, and the opened file must match the checked file before and after the read; note-name rule; 64 KiB cap; UTF-8 with no NUL and no byte-order mark; frontmatter rules; 60 seconds with no change; one run at a time under `.outbox.lock`. A file that differs from the checked one or changes while it is read or sent is not sent or moved and waits for the next run. A file that breaks a rule moves to `rejected/`, and nothing of its name or text is sent. The diagnostic report counts it and names the broken rule as one word. |
| Disk to the network | The run log and machine state in the diagnostic report | The log must be a regular file and no symbolic link. Each line is parsed into a typed event, and a line of another shape or longer than 512 bytes is skipped. Every word must be in its fixed list, and every number, content hash, version, and time must pass its rule. The report is written from checked values, never from raw file bytes. At most 200 lines and 64 KiB per report, one report in 30 minutes, one run at a time under `.diagnostics.lock`. |
| Disk to Claude | The file names in `outbox/rejected/` that the session context carries | At most 5 notes, newest first by modification time; a name is shown only when it is at most 120 bytes of ASCII letters, digits, `-`, `_`, and `.`, and any other name is only counted; the rule beside each name comes from a new check of the note, never from `<name>.reason.txt`, so no text of the reason file or of the note enters the context, and a missing or damaged reason file changes nothing. The context tells Claude to tell the operator first, write a corrected copy into `outbox/` under a valid name, and only then remove the rejected note and its `.reason.txt`, to ask the operator before removing an empty note, and not to open or copy a symbolic link. |
| Content API to disk | The operator name from `whoami` | Written only when it matches `^[a-z0-9][a-z0-9-]{0,31}$`, as the name and one line feed |
| Content API to disk | The answer to a note | The month for `sent/` must read `YYYY-MM`, or the note stays in `outbox/` and the run stops. The request follows no redirect. The reason for `rejected/` loses every control character. |
| Server text to the terminal | An error message | Collapsed onto one line, cut at 200 characters, and stripped of every control character and every character that changes text direction |
| Content API to disk | A note that `admin pull-outbox` writes | Operator, client ID, note name, `received_at`, kind, domain, and each flag are checked again, and the text must match its size and SHA-256. The file name is built from checked values alone. A hard link from a flushed temporary file never replaces an existing file. On Unix, the target directory is flushed before the page's notes are acknowledged, so the file names survive a power loss. `author` and `review_flags` are always written from the server's values, and both come first in the frontmatter, before any line of the operator, so an open quote in the note cannot hide them. A frontmatter with a line break other than LF or CRLF is refused, because a YAML reader could find a second key behind it. |
| Content API to the terminal and dashboard | The fleet view and sync log | Typed parse that refuses unknown fields; client ID, operator, and time rules; control characters stripped from every printed value |
| Content API to the terminal and dashboard | Client diagnostics for `admin diagnose` | Typed parse that refuses unknown fields or words; client ID must match the requested client; time, version, and content hash rules; control characters stripped from every printed value |
| Content API to the client | The answer to a diagnostic report | The client reads the HTTP status and no field of the body. Nothing in the answer changes what the client sends, when it sends, or what it runs. |
| Content API to the whole install | A removal order in the body of a `410` answer to the content check | Ed25519 signature over the served bytes against `REMOVAL_KEYS`, checked before parsing; then typed parse rejecting unknown fields, the single order word `remove`, an `issued_at` time between 2000 and 2099, and the signed client ID matching this client's identifier. An order failing any check removes nothing and keeps installed content. |
| Content API to the client | The answer to a removal report | The client reads nothing of it, status included |
| Disk to the signer | The removal key file that `admin retire` reads | Hexadecimal decode, then PKCS#8 Ed25519 parse. A probe signed with the key must verify against `REMOVAL_KEYS` or the run stops before storing anything. The key is never printed, logged, or sent. |
| Content API to the terminal | The answer to a stored removal order | The same typed parse used for `admin diagnose` removals, verifying the order is present for the requested client |
| Content API to the terminal and dashboard | The removal of a client for `admin diagnose` | Typed parse rejecting unknown fields or words; client ID must match the requested client; time shape check |
| Token endpoint to a header | The access token | Length cap, printable-ASCII rule, and `token_type` must read `Bearer` when present |
| Token endpoint to the clock | `expires_in` | Capped at one hour before checked addition to the clock; an overflowing sum caches nothing |
| Store to the process | `config.enc` | AES-256-GCM authenticates the header and ciphertext before any byte is used |

## Authentication and authorization

`brainmaker` holds a client identifier and a client secret, and exchanges them
for an access token at `POST {SWETSI_JWT_ENDPOINT}/oauth2/token` using HTTP
Basic and the `client_credentials` grant (see
[ADR-0004](adr/0004-client-credentials-token-exchange.md)). Each request asks
for a single scope so a token never carries unused authority: `sync` for reads
and the diagnostic report, `outbox:write` to upload notes (requested only when
a note is ready), and `outbox:read` for admin commands. The client caches one
token per scope in memory for the run and sends `Authorization: Bearer <token>`
on every request under the base URL. With no credential configured it sends no
header. The client performs no authorization of its own; the server decides
what each token may read or write.

When the issuer denies `outbox:write` with `invalid_scope`, push stops with a
notice, waiting notes remain in the outbox, and content sync is unaffected.

`link` probes `outbox:read` and, if granted, `outbox:write` once to determine
the account role without sending either token to the content API. A credential
that reads the outbox and cannot write notes is treated as the administrator's
credential, and `link` wires nothing into Claude (see
[Content is code, once it is linked](#content-is-code-once-it-is-linked)). This
check only configures local wiring and grants no permission.

The server expires access tokens after 10 minutes, bounding the exposure of a
token taken from memory. Tokens stay in process memory and never touch disk.
`brainmaker` drops a cached token 30 seconds before expiration so requests near
the boundary do not fail with an expired token. It caps the usable lifetime at
one hour regardless of `expires_in` and adds the duration with checked
arithmetic so a large value from the server cannot abort the process under
`panic = "abort"`.

Because credentials travel on requests, `url::check_base_url` requires
`https://` on `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`, and `--url`. Plain
`http://` is accepted only for `localhost` or a loopback address, where traffic
never leaves the machine. Userinfo does not affect the host check, so
`http://localhost@evil.example/` is rejected.

`auth::check_token` rejects an access token that is empty, longer than 8192
bytes, or contains any character outside printable ASCII, preventing CRLF
header injection. `Credentials::new` enforces the same printable-ASCII rule on
the client identifier and client secret, and rejects any colon in the client
identifier because HTTP Basic separates the pair with a colon.

No command prints the local client identifier, client secret, or access token.
`status` reports credentials as `absent`, or as their scopes and byte lengths.
`status --json` holds less than those lines, because a document travels further
than a terminal: it says only whether a credential is set, and never its
length. It never holds the name of the operator, only whether one is known. The
base URL and the token URL, and the text of a failed check, which names the URL,
enter the document only with `--endpoints`. The tests
`the_json_names_no_endpoint_unless_asked` and `the_json_names_no_operator` check
these rules.
The admin commands print the client IDs returned by the server so the
administrator can distinguish a user's machines and pass `--client` to
`admin syncs`, `admin diagnose`, or `admin retire`; a client ID alone
authenticates nothing. Unit tests (`the_credentials_summary_never_shows_the_secret`,
`the_credentials_debug_output_never_shows_the_secret`,
`the_settings_debug_output_never_shows_a_value`, and
`the_cache_debug_output_never_shows_the_token`) enforce credential redaction.
The diagnostic report and run log hold no credentials either, enforced by
`a_report_holds_no_credential_no_path_and_nothing_of_a_note`. HTTP 401 and 403
responses produce messages naming only the credential environment variables.

An error about the provisioning file holds no text of the file, because any line
can be a part of a client secret that wrapped onto it. It names a line by its
number and a value by its key, in the printed text and in the debug output. The
same holds for a base URL and a route from the sealed store, the environment, or
`--url`.

An unknown key can also be the rest of a wrapped client secret, with the padding
of base64 as its `=`. The import keeps it, and warns before it removes the file.
The warning names the file and the line number, and never the key, the value, or
their length. The unknown key enters neither the run log nor the diagnostic
report. `--quiet` suppresses this warning, as it does every other warning of the
import.

## Endpoint confidentiality

Nothing in this repository, in the compiled binary, or in a published release
names a deployment host or route layout (see
[ADR-0001](adr/0001-no-compiled-endpoints-and-tls-base-urls.md)).

| Place | Why it holds no endpoint |
|---|---|
| The binary | Only `BRAINMAKER_CONFIG_KEY` and `CARGO_PKG_VERSION` are read at compile time. Unit tests (`config::tests::no_endpoint_is_compiled_into_this_module`, `auth::tests::no_endpoint_is_compiled_into_this_module`, and `cli::tests::the_help_text_names_no_endpoint`) fail the build if a URL with a host enters those modules or the help text. |
| The repository | Every document uses `api.example.test`. The ten route keys let a deployment override every default route name so even the route layout stays outside the repository. |
| Workflow logs | The release workflow takes no URL as input; it builds, checksums, and signs. |
| Release notes and assets | The manifest carries a version and one SHA-256 per platform; `the_manifest_type_carries_no_url` fails the build if a `url` field returns. Release notes come from `CHANGELOG.md`, which must name no endpoint. |

The base URL, OAuth2 endpoint, and custom routes arrive only in the
provisioning file, which is sealed and deleted on first use. A public release
therefore reveals which versions exist and nothing about where they are served.
`config::routes::check_route` checks all ten route paths before use, rejecting `://`,
`..` path segments, spaces, and any character invalid in a URL path.

## Secret handling

| Secret | Where it lives | Protection |
|---|---|---|
| `SWETSI_CLIENT_SECRET` | `~/.brainmaker/confidential/config.enc` | AES-256-GCM, mode `0600` in a `0700` directory |
| `SWETSI_CLIENT_ID` | The same file | The same |
| `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT` | The same file | The same |
| Access token | Process memory only | Never written to disk; expires after 10 minutes on the server and is cached at most one hour by the client |
| `BRAINMAKER_CONFIG_KEY` | GitHub repository secret read at build time | Never committed; `build.rs` emits `cargo:rerun-if-env-changed` so cached builds cannot ship a stale key; dependencies build first with no secret set |
| `BRAINMAKER_SIGNING_KEY` | GitHub repository secret read at release time | Never committed and never placed on an API server; available only to runs triggered by a `v*` tag push and read from the environment so it never touches runner disk |

The manifest signing public key is not secret. It lives in
`signature::PUBLIC_KEYS` and is committed; `brainmaker status` prints the
number of trusted keys on its `signing` line. To rotate a signing key, prepend
the new public key to the list, keep the old key, and release; drop the old key
only after every client runs a build carrying the new key. The old key signs
everything, that release included, until the whole fleet holds the new one; [the
release guide](releasing.md#the-software-key) gives the order. A document
verifies when any key in its list accepts the signature.

`brainmaker-sign keygen` creates the private key file with mode `0600` in one
atomic `create_new` call on Unix and refuses any existing path, including
symbolic links, so a key is never written with looser permissions or through a
link.

The sealed store is written to a mode `0600` temporary file, flushed to the
disk, and renamed over `config.enc`, so neither a crash nor a power loss leaves
a partial file. On Unix the directory is flushed after the rename. The import
then opens `config.enc` again, with a key that it derives anew, and compares the
settings in it with the ones it read. When the store does not open, or holds
other settings, the run fails and the provisioning file stays. The import also
refuses a provisioning file that lies at the path of `config.enc` or of its
temporary file, because it would write over the only copy.

After a successful import, `brainmaker` deletes the plain provisioning file
unless `--keep-config` is passed (which prints a warning on every run because
the file holds the client secret). A deletion failure prints a warning
instructing the operator to remove the file manually.

Provisioning discovery looks only for `brainmaker.env` and `.brainmaker.env`,
never a bare `.env`, so running inside an unrelated project cannot import and
delete that project's file. Once `config.enc` exists, the working directory is
not searched at all, preventing a committed `brainmaker.env` in an arbitrary
repository from overwriting sealed settings during a `SessionStart` hook.
`--config`, `BRAINMAKER_CONFIG`, and a file beside the binary still work when
reissuing endpoints.

A build without `BRAINMAKER_CONFIG_KEY` falls back to a published development
key and reports `key` as `development` (instead of `release`) in
`brainmaker status`. The release workflow fails before building release
binaries if the secret is missing. Rotating `BRAINMAKER_CONFIG_KEY` invalidates
all existing sealed stores and requires every user to import a fresh
provisioning file.

### Release workflow

The GitHub release workflow (`.github/workflows/release.yml`) applies nine
controls:

| Control | Effect |
|---|---|
| Token scope | The workflow token has read-only repository permission; only the manifest job receives write permission to create the GitHub release. |
| Pinned actions | Every GitHub Action is pinned by full commit SHA and updated manually by the maintainer. |
| Checkout credentials | `persist-credentials: false` on every checkout so no token remains on runner disk. |
| Preflight | Before any build starts, the tag must match `Cargo.toml` and `CHANGELOG.md` must contain a section for that version. |
| Tests before builds | Clippy and tests run on Linux, macOS, and Windows before any release build starts, with no secrets in the `test` job; a failure on any platform stops the release. |
| Split build | Dependencies compile first with no secret set; a second build compiles only the `brainmaker` crate with `BRAINMAKER_CONFIG_KEY` set so no dependency build script sees the key. |
| Signing tool | `brainmaker-sign` builds in a step with no secrets set, and the signing step invokes the finished binary. |
| Tag gate | Only a `v*` tag push checks `BRAINMAKER_SIGNING_KEY`, signs the manifest, verifies it against `PUBLIC_KEYS` alone, and publishes the release; manual runs build unsigned rehearsals only. |
| Toolchain | Every job that compiles installs the exact Rust release pinned in `rust-toolchain.toml`. |

### Removal

`brainmaker uninstall` deletes `confidential/config.enc` and its temporary file
along with the rest of the installation. It reads no settings and never imports
a provisioning file. Deleting the local store does not revoke the OAuth2 client
on the server; the administrator must revoke it when a machine leaves service.

Removal touches only a recognized root containing either a parsable
`state.json` or a `config.enc` with the sealed header, and refuses to modify
anything (including `~/.claude`) otherwise. It deletes known paths by name
rather than recursively removing the whole root, and removes symbolic links
without touching their targets.

An administrator-ordered removal runs the same removal code with the same
bounds (see [The removal order](#the-removal-order)). Offboarding a team member
must follow three steps in exact order:

1. Run `brainmaker admin retire <operator>` on the administrator's machine to
   sign and store one removal order per client, stopping further content
   delivery immediately.
2. Wait until the client reports the removal in `brainmaker admin diagnose <operator>`.
3. Revoke the client at the issuer.

Revoking the client first prevents it from obtaining a token to contact the
server, so it never receives the order and its local content remains on disk.

## Input validation

### Content hash

`config::validate_hash` requires exactly 8 ASCII alphanumeric characters before
a hash enters a URL or file path, excluding `/`, `.`, `..`, `%`, and `?`.

### Archive extraction

Because the zip archive arrives over the network, `archive::extract` enforces
five controls:

1. Rejects any entry whose path escapes the destination, including `..`
   segments and drive letters inside a path; strips leading roots from absolute
   paths so they stay inside the destination; on Windows, rejects reserved or
   unstorable names.
2. Rejects symbolic links, which could point outside the destination after
   extraction.
3. Strips setuid, setgid, sticky, group-write, and other-write permission bits
   from every extracted file while preserving owner read and write access.
4. Caps any single entry at 256 MiB.
5. Caps total expanded archive size at 1 GiB to stop zip bombs.

Rejected entries are counted and reported as `Skipped N unsafe archive entries.`
while extraction continues with valid entries.

### Self-update

`self-update` replaces the running executable through five ordered controls:

1. Verifies the manifest's Ed25519 signature over the exact served bytes
   against `PUBLIC_KEYS` before parsing; an empty key list refuses every
   manifest.
2. Verifies the install directory is writable using a probe file before
   downloading.
3. Verifies the downloaded binary matches the 64-hex `sha256` in the signed
   manifest.
4. Executes the staged binary with `--version` and requires stdout to match
   `brainmaker <version>` exactly (preventing substring matches such as
   `0.1.10` for `0.1.1`), catching wrong-architecture builds or mismatched
   files.
5. Replaces the binary with one rename on Unix, so a killed or failed swap
   leaves the old program or the new one. Windows needs two renames, and
   restores the previous binary if the second one fails. No step deletes the
   backup while the program is missing.

An exclusive `.update.lock` under the root serializes updates and clears staged
files left by an interrupted update. After verification, `self-update` also
replaces `<root>/bin/brainmaker` via temporary file and rename when that copy
exists and differs from the running executable, so the `SessionStart` hook does
not stay on a vulnerable older binary. A run that finds nothing newer repairs
an older or damaged copy in the same way. The repair installs only a running
program whose SHA-256 the signed manifest names for this platform, and never
replaces a copy that reports a newer version. A development build is therefore
never installed, and a replayed older manifest never moves the copy back to an
older version. `Config::binary_url` derives the
download URL from the configured base URL, so a manifest cannot redirect
downloads to another host.

On macOS, the hourly LaunchAgent installed by `link` runs `self-update` without
user intervention, applying the same five controls without `--force` so it
never downgrades or reinstalls the same version. The agent runs as the user in
the user's GUI session, writes only under the root and its own property list,
and is removed by `unlink` and `uninstall`.

### Content install

`sync` verifies incoming content in six ordered steps:

1. Verifies the `content/latest` envelope's Ed25519 signature over the served
   bytes against `CONTENT_KEYS` before parsing; an empty key list refuses every
   release.
2. Reads the hash from the signed payload rather than the unsigned `hash` field
   beside it, so the server cannot pair one archive with another's signature.
3. Checks that the signed `sequence` is strictly greater than the installed
   sequence whenever the hash differs from the installed hash (unless `--force`
   is given), refusing missing, equal, or lower sequences once a sequenced
   release is installed. This check runs both before and after acquiring the
   install lock; reinstalling the same hash keeps the higher sequence.
4. Checks that the signed `size_bytes` is greater than 0 and within the 512 MiB
   archive cap.
5. Verifies the downloaded archive matches both the signed size and the signed
   SHA-256 before `archive::extract` opens it.
6. Runs archive extraction controls and swaps the staging directory into
   `content/`.

When the server cannot be reached and `content/` already holds an installed
release, `sync` keeps that content and exits `0` with two `notice:` lines on
stderr so offline laptops can start sessions. A release that fails its
signature check is treated the same way when content is installed without
`--force`: the release is never installed, the installed content stays, the
exit code is `0`, and the run log and diagnostic report record the cause
`signature`. With nothing installed or with `--force`, both failures exit `1`
and change nothing on disk. A network attacker who blocks requests or serves a
forged release can freeze a machine on already-installed content, but cannot
install forged content or replace what is on disk; `brainmaker status` shows
`state     cannot check: <reason>`. By contrast, an older signed release fails
the sequence check with exit code `1` and leaves `content/` unchanged (`--force`
allows a single-machine rollback). A legacy `state.json` without a sequence
accepts any signed release until the first sequenced install completes.

### Three signing keys, held by different parties

`signature::PUBLIC_KEYS` verifies software manifests, `CONTENT_KEYS` verifies
content releases, and `REMOVAL_KEYS` verifies removal orders. A unit test fails
the build if any key appears in more than one list.

Keeping these keys separate makes automated content publishing safe: the deploy
host holds the content signing key so shared vault updates publish
automatically, and a compromise there yields only what the `publish` scope
already controls, never the ability to replace client binaries. The release
workflow extracts each key block independently so a manifest signed with the
content key cannot pass verification.

The removal key lives on the administrator's machine at
`~/.brainmaker/removal-signing.key`. Keeping it in its own list ensures routine
offboarding never brings the software key onto a laptop and limits a removal
key compromise to uninstalling `brainmaker`, which a reinstall repairs.
`admin retire` reads the file through `removal::Signer`, and no command writes,
prints, or transmits it. Because `uninstall` does not delete files `brainmaker`
did not create, rotate `REMOVAL_KEYS` (prepend new key, release, then drop old
key after the fleet updates) when an administrator who held the key leaves.

### Content is code, once it is linked

`brainmaker link` registers a `SessionStart` hook and symlinks content skills
into `~/.claude`. Because Claude reads those files as instructions on every
session and extracted scripts keep their owner-executable bit, publishing
content controls code executed on synced machines.

Two controls limit that surface. Content signing restricts publication to the
content key holder rather than anyone able to modify the API host. In addition,
`link` registers only the `SessionStart` hook at user scope; `PreToolUse`,
`PostToolUse`, `PreCompact`, and `Stop` hooks remain project-scoped so they do
not fire on every tool call across unrelated repositories.

On a machine whose `~/.claude/settings.json` holds the `SessionStart` hook of
this root, `sync` links each new skill of a signed release without another
`link` run and removes the link of a skill the release dropped. The same signed
content already controls the linked skills and the briefing, so this gives the
content key holder no new power. A machine without that hook gets no link.

Because the hook and LaunchAgent pass commands to a shell, `link` double-quotes
the binary path and root path, escaping `$`, backtick, `"`, and `\`, and
rejects any path containing a control character. Edits to `settings.json` and
`CLAUDE.md` use a temporary file and rename, and stop if an existing file
cannot be read as text.

The administrator's Claude instance must not load operator instructions while
holding a credential that can read every note. `link` therefore queries the
issuer for the account's role before writing anything. For a credential with
`outbox:read` and without `outbox:write`, `link` connects no skills, writes no
hook or `CLAUDE.md` block, removes any earlier bridge entries, and schedules
`self-update` alone. An ambiguous role check stops `link` without changes. A
credential holding both `outbox:write` and `outbox:read` receives the bridge
because that user is also an operator; grant both scopes only when necessary,
and note that `pull-outbox` marks notes collected for any admin who runs it.

### The notes

Outbox notes are the first upload path from disk to network, bounded by the
controls in [Trust boundaries](#trust-boundaries). Two further properties hold.
First, the server assigns the operator name on each note from the
authenticating credential; the note's `author` line is only a claim kept
separate by the server, and `~/.brainmaker/operator` written from `whoami` is
strictly a convenience for Claude (any malformed file reads as absent). Second,
only notes accepted or already held by the server move to `sent/`; notes that
fail local validation never leave the machine, and `uninstall` preserves
`outbox/` because unsent notes exist nowhere else.

The session context leaves out the reason text because a reason file can quote
the note or the server, and the context reaches Claude as instructions. A plain
name there is still chosen by whoever wrote the note, and Claude reads the
rejected note itself when it corrects it, so the context tells Claude to treat
the name, the note, and its reason file as data.

### The diagnostic report

The diagnostic report is the second upload path from disk to network, allowing
an administrator to see why a client sends no notes without touching the
machine (see [ADR-0016](adr/0016-client-pushed-structured-diagnostics.md)).

The client decides what and when to send. The server cannot request a report,
select its contents, or instruct the client to run anything. `sync` sends
reports on a compile-time interval and ignores the response body completely,
checking only the HTTP status.

No field holds free text. Every value belongs to one of five constrained types:

| Kind of value | Examples |
|---|---|
| A word from a fixed list | `sync`, `push.rejected`, `unreachable`, `kind`, `present` |
| A bounded number | Counts from 0 to 100000, HTTP statuses from 100 to 599, timestamps within years 2000 to 2099 |
| A content hash | 8 lowercase hexadecimal characters |
| A version | Two to four dot-separated digit groups with an optional suffix of at most 16 characters |
| An event ID | 16 random hexadecimal characters |

Error messages (which can contain URLs or server text) and note rejection
reasons (which can quote notes) never enter the run log; failures are recorded
as a `Cause` and refused notes as a `Rule`. The version rule is narrower than
the software manifest rule so token-like strings cannot fit.

The local run log file (`diagnostics.jsonl`) is treated as untrusted input
because any process running as the user can edit it. Before sending,
`diagnostics::run_log::read_log` refuses symbolic links, reads at most 512 KiB,
parses each line into a typed `Event`, validates every value, and skips any line
that fails. The server enforces the same schema and stores no unrecognized values.

To report Claude wiring, the client reads `~/.claude/settings.json`,
`~/.claude/CLAUDE.md`, and symlink targets under `~/.claude/skills/`, sending
only whether its own hook entry and block exist and how many skill links point
to `content/`. Only tokens with `outbox:read` can read reports from the server;
no route returns reports to regular clients. Reporting runs after content sync
and outbox push, prints nothing on failure, never changes exit status, skips
runs without a `sync` token, and has a 10-second total timeout. Server-side
retention rules live in the server documentation.

### The removal order

The removal order is the single action `brainmaker` executes on another party's
word, allowing an administrator to remove synced content when a person leaves
the team (see [ADR-0017](adr/0017-signed-removal-order.md)).

Issuing an order requires both the removal signing key and an administrator's
`outbox:read` credential. Possession of only the key cannot publish to the
server; possession of only the credential can retire the client on the server
and stop content delivery, but any forged order is rejected by the client.
Before uploading, `admin retire` verifies its key against `REMOVAL_KEYS` in the
running binary and asks the administrator to confirm target clients by name.

Only a holder of a key in `REMOVAL_KEYS` can authorize client removal. `sync`
verifies the signature over the exact `410` response bytes before parsing. A
compromised server cannot forge an order, and a build with an empty
`REMOVAL_KEYS` ignores all orders (`brainmaker status` shows the key count).

Each order names a single `client_id`, which the client compares against its
own identifier so the server cannot replay one user's order against another
machine or wipe a fleet with one signature. A client with no configured
credentials obeys no order.

The order's capability is fixed to `uninstall`: it removes the `~/.claude`
bridge and recognized files under the root, naming no arbitrary path or
command. Its only signed choice is whether `outbox/` is kept or removed.
Unknown JSON fields are rejected so future fields never pass unread.
A file in `~/.claude` that `brainmaker` cannot safely change, such as a
`CLAUDE.md` with a damaged block, is never rewritten, because a guess could
delete the user's own text, and the synced content and the sealed credentials
go all the same.

Removal is never silent: `sync` prints that the administrator ordered removal
and what remained, even under `--quiet`, and `brainmaker --help` documents the
mechanism. Orders have no expiration and no replay guard because a removed
client keeps no state; a retired client ID is permanently spent and refused
restoration by the server. A refused order changes nothing: installed content
stays, `sync` exits `0`, and the run log records status `410` with a typed
`Cause` (`signature` when signature verification fails).

After removal, the client sends a fixed-word, bounded-number removal report
naming whether cleanup finished, whether the root directory stayed, and how
many unsent notes remained, ignoring the server's response completely.

The removal order is a best-effort cleanup, not a guarantee of data erasure:

- It never reaches a machine that stops contacting the server or whose client
  was already revoked at the issuer.
- It does not remove manual copies of `content/` or copies of the binary placed
  outside the root.
- It does not revoke the client at the issuer; revoke after the removal report
  appears in `admin diagnose`.

Treat synced content as known to every person who received it.

### Size caps

| Input | Cap |
|---|---|
| Provisioning file | 64 KiB |
| One note in the outbox | 64 KiB |
| Answer to a note, `whoami` answer, and diagnostic report answer | 64 KiB |
| One diagnostic report | 64 KiB, and 200 lines of the run log |
| Run log on disk (`diagnostics.jsonl`) | 256 KiB; trimmed to newest 128 KiB past cap |
| Agent log on disk (`agent.log`) | 1 MiB; cut in place at the start of `sync` to at most the last 256 KiB, from a line start |
| One line of the run log | 512 bytes; longer lines are skipped |
| Diagnostics and removal responses for one client (`admin diagnose`) | 4 MiB each |
| `410` response carrying a removal order | 64 KiB |
| One page of notes for `admin pull-outbox` | 8 MiB; past it the client asks again with half as many notes and keeps the smaller size for the run |
| Fleet view and one client's sync log | 4 MiB |
| Content manifest and software manifest | 1 MiB |
| Content archive | 512 MiB |
| One archive entry | 256 MiB |
| One archive after expansion | 1 GiB |
| Replacement binary | 128 MiB |

Every network and file cap reads one byte past the limit so oversized bodies
fail rather than silently truncating. Response caps measure bytes after
decompression. The constants are defined in the `config`, `provision`,
`remote`, `diagnostics::report`, `diagnostics::run_log`, `schedule`, `admin`,
and `admin::pull_outbox` modules.

The session context is an output, kept within 10,000 bytes because Claude
Code moves a longer one to a file; it is shortened at a line end with a
notice, and its constant is in `link::context`. See
[brainmaker(1)](man/brainmaker.md#session-context-output) for the rules.

## Dependency policy

| Crate | Requirement | Features | Role |
|---|---|---|---|
| `ring` | `=0.17.14` | `alloc`, `dev_urandom_fallback` | AES-256-GCM, HKDF-SHA256, SHA-256, and Ed25519 verification |
| `serde` | `=1.0.230` | `derive`, `std` | Typed parsing of manifests, server answers, and state files |
| `serde_json` | `=1.0.157` | `preserve_order`, `std` | JSON, with the key order of `settings.json` kept |
| `thiserror` | `=2.0.21` | `std` | The derived error types of the modules |
| `ureq` | `=3.5.2` | `gzip`, `rustls` | HTTP client with TLS through `ring` |
| `zip` | `=9.10.0` | `deflate-flate2-zlib-rs` | Archive extraction (no zopfli compressor) |

Every requirement in `Cargo.toml` is an exact `=` pin with
`default-features = false` and only the required features enabled. The release
workflow runs `cargo build --release --locked`, so every release builds the
exact versions in `Cargo.lock`. Changing any direct or transitive crate version
requires committing `Cargo.lock` and passing code review. `rust-toolchain.toml`
pins Rust `1.100.1`, and `Cargo.toml` sets `rust-version = "1.100"`. The choice
of `ureq`, `ring`, and `zip` outside `arch`'s pilot crate list is declared in
`arch.toml` under [ADR-0018](adr/0018-minimal-dependency-set-and-arch-crate-deviation.md).

`ureq` stays pinned at `=3.5.2` for now: from `3.6` onward its `rustls` feature
selects `aws-lc-rs`, a second crypto library beside `ring`, and keeping `ring`
requires adding `rustls` as a direct dependency with its `ring` feature and
supplying its crypto provider explicitly.

No automated workflow updates dependencies or reports security advisories. The
maintainer checks `Cargo.lock` crates and workflow actions against published
advisories before every release and updates them through pull requests on the
development forge.

## Reporting a vulnerability

Report vulnerabilities privately through GitHub's private vulnerability
reporting on the Security tab of
[damac-italia/brainmaker](https://github.com/damac-italia/brainmaker/security/advisories/new).
Do not open a public issue.

Include the version from `brainmaker --version`, the key type and signing-key
counts from `brainmaker status`, and the steps to reproduce. Note that private
vulnerability reporting must remain enabled in the GitHub repository's
Settings > Code security page for the advisory link to accept reports.
