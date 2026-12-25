+++
title = "Server HTTP API"
kind = "reference"
aliases = ["server-api", "http-api", "api", "routes", "diagnostic-report", "removal-order"]
verified = 2026-12-25
related = ["INDEX.md", "man/brainmaker.env.md", "man/brainmaker.md", "man/brainmaker-sign.md", "releasing.md", "architecture.md"]
+++

# Server HTTP API

`brainmaker` exchanges content, software, notes, diagnostics, and removal orders with the server over fifteen HTTP routes under its API base, plus one token endpoint under its JWT endpoint. The provisioning file sets both URLs and every route path; [brainmaker.env(5)](man/brainmaker.env.md) defines the keys and their defaults. [brainmaker(1)](man/brainmaker.md) documents the local commands and outbox rules, while [releasing.md](releasing.md) and [brainmaker-sign(1)](man/brainmaker-sign.md) document the tools that produce the signed files these routes serve.

## General rules

Fifteen routes sit under `BRAINMAKER_API_BASE`. The token endpoint sits under `SWETSI_JWT_ENDPOINT`, and the two hosts may differ. Both base URLs use `https://`. A plain `http://` URL is accepted only when its host is `localhost` or a loopback address, because `brainmaker` sends a credential on every request and that credential never leaves the machine on a loopback connection.

`brainmaker` sends `Authorization: Bearer <token>` on every request under the base URL when a credential is configured, and sends the `User-Agent` `brainmaker/<version>` on every request. The token endpoint uses HTTP Basic authentication instead. Requests carry `Accept-Encoding: gzip`; the client expands gzip responses transparently and counts each response size cap against the decompressed bytes.

Timeouts are 10 seconds to connect, 20 seconds total for a text request, 300 seconds total for a download, and 10 seconds total for the diagnostic report and for the removal report. The client follows at most 10 redirects and fails past that limit. A request under the base URL that carries a body follows none, because a redirect can turn it into a `GET` without the body. The client then treats the `3xx` status as the answer. It never resends `Authorization` on a redirected request.

Every response body has a size cap enforced while it is read; each route below names its cap and the behavior past it. Error bodies are read up to 4 KiB and error messages stop at 200 characters.

Every route name below is the default. Each one has a key in the provisioning file, so a deployment can serve these requests at any path it likes:

| Route | Key | Default |
|---|---|---|
| Token | `SWETSI_TOKEN_PATH` | `oauth2/token` |
| Latest hash | `BRAINMAKER_CONTENT_LATEST_PATH` | `content/latest` |
| Content archive | `BRAINMAKER_CONTENT_ARCHIVE_PATH` | `content/{hash}.zip` |
| Software manifest | `BRAINMAKER_SOFTWARE_MANIFEST_PATH` | `software/brainmaker` |
| Replacement binary | `BRAINMAKER_SOFTWARE_BINARY_PATH` | `software/brainmaker-{version}-{platform}{ext}` |
| Note upload | `BRAINMAKER_OUTBOX_PATH` | `outbox`, then `/<note name>` |
| Operator name | `BRAINMAKER_WHOAMI_PATH` | `whoami` |
| Diagnostic report, and the removal report | `BRAINMAKER_DIAGNOSTICS_PATH` | `diagnostics`, and `/removal` under it |
| Notes for the admin, and their acknowledgement | `BRAINMAKER_ADMIN_OUTBOX_PATH` | `admin/outbox`, and `/ack` under it |
| Fleet view, one client's sync log, one client's diagnostics, and one client's removal, to store and to read | `BRAINMAKER_ADMIN_CLIENTS_PATH` | `admin/clients`, and `/<client_id>/syncs`, `/<client_id>/diagnostics`, and `/<client_id>/removal` under it |

A laptop package never carries the two admin keys. Only the admin commands read them.

`brainmaker` substitutes `{hash}`, `{version}`, `{platform}`, and `{ext}`. `{ext}` is `.exe` on Windows and empty everywhere else. A route is a path under its base URL: a value holding `://`, a `..` segment, or a space fails at load, and a leading `/` is stripped.

## Routes

### `POST {jwt_endpoint}/{token route}`

Returns an access token for the client-credentials grant.

```text
Authorization: Basic base64(client_id:client_secret)
Content-Type: application/x-www-form-urlencoded

grant_type=client_credentials&scope=sync
```

`brainmaker` names one scope in every request rather than relying on a server default: `sync` for every read and for the diagnostic report, `outbox:write` for the notes, asked for only when a note is ready, and `outbox:read` for the admin commands. `link` asks for the two outbox scopes once, to learn the role. It keeps one token per scope for the run. An answer of `400` or `401` whose body is `{"error": "invalid_scope"}` means the issuer does not grant that scope to the client: the push stops with a notice, and the sync is not affected.

```json
{ "access_token": "…", "token_type": "Bearer", "expires_in": 600, "scope": "sync" }
```

| Field | Rule |
|---|---|
| `access_token` | Required. 1 to 8192 bytes of printable ASCII. A control character fails the run, because the value goes into a header. |
| `token_type` | Optional. `Bearer` in any case. Any other value fails the run. |
| `expires_in` | Optional, in seconds. It defaults to 600. The client uses at most 3600 of it, and stops using the token 30 seconds before that time ends. |

The response body is read up to 64 KiB. One run gets one token per scope and reuses it, so a server that issues a 10-minute token serves one token request per scope per run.

| Status | Message the client prints |
|---|---|
| 400, 401 | `the token endpoint rejected the client credentials with HTTP <code>; check SWETSI_CLIENT_ID and SWETSI_CLIENT_SECRET, and check that the client may ask for the scope <scope>` |
| 404 | `the token endpoint returned HTTP 404 Not Found; check SWETSI_JWT_ENDPOINT and SWETSI_TOKEN_PATH` |
| other | `the token endpoint returned HTTP <code>` |

Each message ends with the message the endpoint itself returned, after a colon. An OAuth2 endpoint answers `{"error": "invalid_client"}`, and it may add an `error_description`; the client prints the pair as `invalid_client: <description>`. A body that is not that JSON object is printed as it stands. Either way the text is collapsed onto one line, loses every control character and every bidirectional formatting character, and stops at 200 characters.

### `GET {base}/{latest hash route}`

Returns the signed description of the current content.

```json
{
  "hash": "a1b2c3d4",
  "payload": "{\"hash\":\"a1b2c3d4\",\"sha256\":\"<64 hex>\",\"size_bytes\":1152430,\"sequence\":1760000000}",
  "signature": "<128 hex>"
}
```

| Field | Rule |
|---|---|
| `hash` | Exactly 8 ASCII alphanumeric characters. The client ignores it and reads the hash inside `payload`. |
| `payload` | Required. The signed document, byte for byte. |
| `signature` | Required. Ed25519 over the `payload` bytes, as 128 hexadecimal characters. |

The client verifies `signature` over `payload` against `CONTENT_KEYS` before it parses anything, then reads these fields from the payload:

| Field | Rule |
|---|---|
| `hash` | Exactly 8 ASCII alphanumeric characters. |
| `sha256` | 64 hexadecimal characters, the digest of the archive. |
| `size_bytes` | Above 0 and at or below 512 MiB. |
| `sequence` | Optional. A whole number, higher for a later release. `brainmaker-sign` writes the time of signing. The client refuses a release whose sequence is not higher than the installed one. |

A response with no `payload` or no `signature` keeps the installed content when content is already present without `--force`: `sync` prints two `notice:` lines to stderr and exits 0. With nothing installed or with `--force`, the run fails and nothing on disk changes. The bare `hash` is kept beside them so a client older than the signing change keeps working, which is what lets a deployment publish signatures before its fleet updates. The payload carries no URL: the client derives the download address from its own base URL, so a signed document cannot move the download to another host.

The response body is read up to 1 MiB. Serve this route with `Cache-Control: no-store`; a cached response makes the client skip an update that is already published.

For a client that holds a removal order, the server answers `410 Gone` in place of a release, with `Cache-Control: no-store`:

```json
{
  "error": "a removal order is stored for this client, so the server gives it no content",
  "removal": {
    "payload": "{\"order\":\"remove\",\"client_id\":\"the-client-id\",\"outbox\":\"keep\",\"issued_at\":1791300000}",
    "signature": "<128 hex>"
  }
}
```

The client reads that body up to 64 KiB, verifies `removal.signature` over the `removal.payload` bytes against `REMOVAL_KEYS` before it parses anything, and then applies the rules of [the removal order](#removal-order). A `410` with no `removal` object is an error like any other status. A client older than the order reads the `410` as a failed check, prints the `error` text in a notice, keeps its content, and exits 0. The server must serve the software routes to such a client, so that it can update and then obey.

The request carries three headers in which the client reports itself. The server may record them. Nothing that the client does depends on them.

| Header | Value |
|---|---|
| `Brainmaker-Platform` | The platform key, such as `darwin-arm64` |
| `Brainmaker-Content` | The installed hash, or `none` when `state.json` names none or `content/` is missing |
| `Brainmaker-Outbox` | The count of notes that wait in the outbox |

### `GET {base}/{content archive route}`

Returns the zip archive for one hash. `{hash}` is the validated value from the route above.

| Condition | Client behavior |
|---|---|
| Body larger than 512 MiB | The partial file is deleted and the run fails |
| Empty body | The file is deleted and the run fails |
| Not a zip archive | The run fails; `content/` is untouched |

### `GET {base}/{software manifest route}`

Returns the signed software manifest. Serve the file that `brainmaker-sign` produces, unchanged, byte for byte. The client checks the signature before it parses anything.

```json
{
  "payload": "{\n  \"version\": \"0.2.0\",\n  \"platforms\": { ... }\n}\n",
  "signature": "15741a4f769ab359…"
}
```

| Field | Rule |
|---|---|
| `payload` | The manifest, as a JSON string. The signature covers exactly these bytes. |
| `signature` | 128 hexadecimal characters: the Ed25519 signature over `payload` |

The manifest inside `payload` is:

```json
{
  "version": "0.2.0",
  "platforms": {
    "darwin-arm64": {
      "sha256": "e2959e4c4f210dbdfe848f49776a32279362a52760bbd0b26e3effb6cd0df350"
    },
    "darwin-x86_64": { "sha256": "..." },
    "linux-x86_64":  { "sha256": "..." }
  }
}
```

| Field | Rule |
|---|---|
| `version` | 1 to 64 characters of digits, dots, hyphens, plus signs, and ASCII letters |
| `platforms` | One key per platform, spelled `<os>-<arch>`. The client reads only its own key. |
| `sha256` | 64 hexadecimal characters, in either case |

The manifest carries no URL. The client derives the download address from its own base URL and `BRAINMAKER_SOFTWARE_BINARY_PATH`, so a published manifest names no host, and a manifest cannot move a download to another host.

Because the signature covers the bytes rather than a re-serialization, any proxy that reformats this JSON body breaks every client. Serve it as a static file. The client reads the body up to 1 MiB. Serve this route with `Cache-Control: no-store`.

Platform keys use `darwin` for macOS and `arm64` for `aarch64`. Run `brainmaker status` to read the key a given machine asks for. A machine whose key is absent from the manifest gets an error naming the keys that are present.

### `GET {base}/{software binary route}`

Returns one replacement binary. The client asks for the route with `{version}`, `{platform}`, and `{ext}` filled in, so the served file names must match the route you configure. The default route asks for `software/brainmaker-0.2.0-darwin-arm64`, which is the name the release workflow produces.

The client reads the body up to 128 MiB, checks its SHA-256 against the signed manifest, and runs it with `--version` before it swaps. The output, with surrounding white space removed, must be exactly `brainmaker <version>`, where `<version>` is the manifest version.

### `GET {base}/{whoami route}`

Returns the operator of the client that the token names, with the `sync` token.

```json
{ "client_id": "brainmaker-sync-operator", "operator": "operator", "display_name": "Operator" }
```

The client reads `operator` alone: a name, or `null` when the server names no operator. It reads the body up to 64 KiB. Serve this route with `Cache-Control: no-store`.

### `POST {base}/{outbox route}/<name>`

Receives one note, with an `outbox:write` token. `<name>` must match `^[0-9]{4}-[0-9]{2}-[0-9]{2}-[a-z0-9][a-z0-9-]{0,99}\.md$`. The body is the file as it is on disk, with `Content-Type: text/markdown; charset=utf-8`. The note file is 1 byte to 64 KiB of valid UTF-8 with no NUL and no byte-order mark, and its frontmatter follows the rules in [brainmaker(1)](man/brainmaker.md), including the ban on a frontmatter line break other than LF or CRLF; the server applies the same rules, but it can still hold a note from a client older than that line-break rule.

| Status | The client |
|---|---|
| `201` | Moves the note to `sent/`. The body must carry `received_at`, ISO 8601, in the time zone of the server's report, such as `2026-09-29T18:12:40+02:00`. Without a `received_at` that starts with `YYYY-MM`, the client keeps the note and stops the run. |
| `200` | The same, `received_at` included. The server already held these bytes. |
| `400`, `413` | Moves the note to `rejected/`, with the reason from `{"error": "..."}` |
| any other | Keeps the note, and stops the run |

The client reads the answer body up to 64 KiB. It removes every control character and every bidirectional formatting character from the reason before the reason reaches a file or the terminal.

### `POST {base}/{diagnostics route}`

Receives the diagnostic report of the client that the token names, with the `sync` token. The body is JSON, with `Content-Type: application/json`, of at most 64 KiB:

```json
{
  "schema": 1,
  "state": {
    "at_unix": 1790683200,
    "software": { "version": "0.2.0", "platform": "darwin-arm64" },
    "content": { "installed_hash": "a377aa94", "installed_at_unix": 1790500000, "present": true },
    "link": { "hook": "present", "block": "present", "skills": 12, "agent": "present" },
    "outbox": {
      "waiting": 0, "rejected": 4, "sent": 0, "ignored": 0,
      "last_push_at_unix": null, "last_push_notes": null, "operator": true
    }
  },
  "events": [
    { "id": "9f86d081884c7d65", "at_unix": 1790683100, "command": "sync", "code": "push.rejected", "rule": "kind", "count": 3 }
  ]
}
```

[The diagnostic report](#diagnostic-report) gives the rule of every field. `schema` is 1. Nothing in the body names the client: the server takes it from the token.

| Status | The client |
|---|---|
| `2xx` | Records the report as stored, and the last line that it sent |
| any other, or no answer | Keeps the lines for the next report, and waits 30 minutes before the next try |

The client reads the answer up to 64 KiB, and reads its status alone. The server must apply the rules of the fields too, and must store no value that breaks one.

### `POST {base}/{diagnostics route}/removal`

Receives the removal report of the client that the token names, with the `sync` token. It is the last request of a client that obeyed its removal order. The body is JSON, with `Content-Type: application/json`:

```json
{"schema":1,"outcome":"removed","root":"kept","notes_unsent":2}
```

[The removal order](#removal-order) gives the rule of every field. Nothing in the body names the client. The route has no key of its own in the provisioning file: it is `/removal` under the diagnostics route.

The client reads nothing of the answer, its status included: brainmaker is removed by then. A server older than this route answers 404, and the removal is the same. The server must store no value that breaks its rule, and a later report must never replace one that says `removed`.

### `GET {base}/{admin outbox route}?limit=<N>`

Returns the notes that nobody acknowledged, oldest first, with an `outbox:read` token.

```json
{ "notes": [ { "id": "5b1c…", "operator": "operator", "client_id": "brainmaker-sync-operator",
  "name": "2026-09-29-lezioni-damac-firma.md", "kind": "fact", "domain": "damac", "flags": ["iban"],
  "sha256": "…", "size_bytes": 812, "received_at": "2026-09-29T18:12:40+02:00", "body": "---\n…" } ] }
```

`N` is from 1 to 200, and the default is 100. The client asks for 100 notes a page, then 100 plus the number of notes that failed in this run and still wait, at most 200. It reads a page up to 8 MiB; when a page exceeds that cap, it asks again with half as many notes and keeps the smaller size for the rest of the run. A field that it does not know fails the command.

### `POST {base}/{admin outbox route}/ack`

Marks notes as collected, with an `outbox:read` token. The body is `{"ids": [...]}`, and the answer is `{"acked": n}`. The client reads the answer up to 64 KiB.

### `GET {base}/{admin clients route}`

Returns the fleet view, with an `outbox:read` token. The client reads it up to 4 MiB, and refuses any other shape: a field that it does not know, a client ID or an operator outside its rule, or a time of another shape.

### `GET {base}/{admin clients route}/<client_id>/syncs?limit=<N>`

Returns one client's sync log, newest first, with an `outbox:read` token. The client checks the client ID before it becomes a path segment, and reads the log up to 4 MiB.

### `GET {base}/{admin clients route}/<client_id>/diagnostics?limit=<N>`

Returns the last report of one client and the newest `N` lines of its run log, newest first, with an `outbox:read` token. `admin diagnose` always asks this route with `limit=1000` so findings read up to 1000 lines, then trims `events` to `--limit` for output. The client checks the client ID before it becomes a path segment, and reads the body up to 4 MiB.

```json
{
  "client_id": "brainmaker-sync-operator",
  "report": {
    "received_at": "2026-10-05T10:00:04+02:00", "at": "2026-10-05T10:00:02+02:00",
    "version": "0.2.0", "platform": "darwin-arm64",
    "content": { "installed_hash": "a377aa94", "installed_at": "2026-10-01T09:00:00+02:00", "present": true },
    "link": { "hook": "present", "block": "present", "skills": 12, "agent": "present" },
    "outbox": { "waiting": 0, "rejected": 4, "sent": 0, "ignored": 0, "last_push_at": null, "last_push_notes": null, "operator": true },
    "events_dropped": 0
  },
  "events": [
    { "id": 4812, "at": "2026-10-05T10:00:02+02:00", "command": "sync", "code": "push.rejected",
      "cause": null, "status": null, "rule": "kind", "count": 3, "hash": null, "version": null }
  ]
}
```

`report` is `null` for a client that sent none. Every time is in the time zone of the server's report, with its offset. A field that the client does not know fails the command, and so does a `command`, a `code`, a `cause`, a `rule`, or a link word that it does not know.

### `PUT {base}/{admin clients route}/<client_id>/removal`

Stores a signed removal order for one client, with an `outbox:read` token, and retires that client. `admin retire` sends it. The body is the envelope, as JSON:

```json
{
  "payload": "{\"order\":\"remove\",\"client_id\":\"brainmaker-sync-operator\",\"outbox\":\"keep\",\"issued_at\":1791300000}",
  "signature": "<128 hex>"
}
```

The answer is the body that the `GET` on the same path returns, and the command reads it the same way, up to 4 MiB: `removal` must be there, for the client that was asked for. The server must give that client no content from then on, and must give it the order with the next content check. It must store the payload byte for byte: the signature covers those bytes. A server older than this route answers 404, and the command then says that the server did not take the order.

### `GET {base}/{admin clients route}/<client_id>/removal`

Returns the removal order of one client and what came of it, with an `outbox:read` token. `admin diagnose` asks it for a retired client alone, and `admin retire` asks it to learn which clients already hold an order. The client checks the client ID before it becomes a path segment, and reads the answer up to 4 MiB.

```json
{
  "client_id": "brainmaker-sync-operator",
  "removal": {
    "ordered_at": "2026-10-06T12:00:00+02:00",
    "ordered_by": "brainmaker-admin-maintainer",
    "outbox": "keep",
    "served_at": "2026-10-06T12:05:00+02:00",
    "report": { "received_at": "2026-10-06T12:05:01+02:00", "outcome": "removed", "root": "kept", "notes_unsent": 2 }
  }
}
```

`removal` is `null` for a client with no order. `served_at` is `null` until the server gave the order to the client, and `report` is `null` until the client reported. The answer never holds the signed document. A field or a word that the command does not know fails it, and so does the removal of another client than the one it asked for. A server older than this route answers 404, which `admin diagnose` reads as no order.

### Error responses

| Status | Message the client prints |
|---|---|
| 401, 403 | `the server rejected the request with HTTP <code>; check that SWETSI_CLIENT_ID is configured, and that the client may read this route with the scope <scope>` |
| 404 | `the server returned HTTP 404 Not Found` |
| other | `the server returned HTTP <code>` |
| timeout | `the request timed out` |
| DNS failure | `cannot resolve the host name` |
| body past the limit | `the body of <url> is larger than the limit of <n> bytes` |

Every status message ends with the message the server itself returned, after a colon. A server that answers `{"error": "..."}` contributes that string, so an empty deployment reads `the server returned HTTP 404 Not Found: no content release is published` rather than the status alone. A body that carries both `error` and `error_description` contributes `<error>: <description>`. A body that is not that JSON object is printed as it stands, which keeps a proxy's own page readable. Either way the text is collapsed onto one line, loses every control character and every bidirectional formatting character, and stops at 200 characters. The two transport rows and the size row carry no such message. A download that fails for any reason after its file was created removes that file.

## Diagnostic report

A client tells the server what it did, so that the admin can see why it sends no note. The client decides what it reports. The server never asks for a report, and nothing in its answer changes what `brainmaker` does.

### Run log

`sync`, `push`, `self-update`, `link`, and `unlink` append one line for each thing that they did to `<root>/diagnostics.jsonl`. A line is one JSON object:

```json
{"id":"9f86d081884c7d65","at_unix":1790683100,"command":"sync","code":"push.rejected","rule":"kind","count":3}
```

| Field | Rule |
|---|---|
| `id` | 16 lowercase hexadecimal characters, drawn at random. The server stores a line once. |
| `at_unix` | Seconds since the Unix epoch, within the years 2000 to 2099 |
| `command` | `sync`, `push`, `self-update`, `link`, or `unlink` |
| `code` | One word of the table below |
| `cause` | Optional. `unreachable`, `http`, `credentials`, `scope`, `signature`, `order`, or `other` |
| `status` | Optional. The HTTP status of the answer, from 100 to 599 |
| `rule` | Optional. `symlink`, `not_a_file`, `unreadable`, `name`, `size`, `text`, `frontmatter`, `kind`, `domain`, or `server` |
| `count` | Optional. A number from 0 to 100000 |
| `hash` | Optional. A content hash of 8 lowercase hexadecimal characters |
| `version` | Optional. Two to four groups of one to five digits joined by dots, such as `0.2.0`, optionally followed by `-` or `+` and 1 to 16 letters, digits, dots, and hyphens |

| Code | Written when | Carries |
|---|---|---|
| `content.up_to_date` | The installed content is the release that the server offers | `hash` |
| `content.updated` | The run installed a release | `hash` |
| `content.unreachable` | The release could not be read, and the installed content stays | `hash`, `cause`, `status` |
| `content.busy` | Another run was installing | `hash` |
| `content.failed` | The content step failed | `cause`, `status` |
| `operator.failed` | The server did not answer `whoami` | `cause`, `status` |
| `push.sent` | The server holds `count` more notes | `count` |
| `push.rejected` | `count` notes broke `rule` and moved to `rejected/` | `rule`, `count` |
| `push.settling` | `count` notes changed in the last 60 seconds and wait | `count` |
| `push.stopped` | The push stopped, and the notes that were not sent stay | `cause`, `status` |
| `push.busy` | Another run was sending the notes | nothing |
| `push.failed` | The push failed on this machine | `cause` |
| `update.current` | This program is the newest published build | `version` |
| `update.available` | A newer build is published, and `--check` installed nothing | `version` |
| `update.installed` | The run installed that build | `version` |
| `update.no_build` | That version is published with no build for this platform | `version` |
| `update.failed` | `self-update` failed | `cause`, `status` |
| `link.done`, `unlink.done` | The command ran to its end | nothing |
| `link.failed`, `unlink.failed` | The command failed | `cause` |

A step that worked and changed nothing leaves no line, except the content step, so every `sync` leaves one line at least.

| Cause | Meaning |
|---|---|
| `unreachable` | No answer came: the connection, the name lookup, or the wait failed |
| `http` | The server answered with a status that is not a success |
| `credentials` | The issuer refused the client credentials |
| `scope` | The issuer does not grant the scope that the step needs |
| `signature` | No key that this binary trusts signed the document |
| `order` | The content release is not newer than the installed one |
| `other` | Any other failure |

| Rule | Meaning |
|---|---|
| `symlink` | The entry is a symbolic link |
| `not_a_file` | The entry is not a regular file |
| `unreadable` | The file could not be read, or it changed while push read it |
| `name` | The name is not `YYYY-MM-DD-<slug>.md` |
| `size` | The note is larger than the limit |
| `text` | The body is empty, is not UTF-8, or holds a NUL or a byte-order mark |
| `frontmatter` | The frontmatter does not have the shape that the rules give it |
| `kind` | `kind` is absent, or is not one of the four values |
| `domain` | `domain` is absent, or is not a slug |
| `server` | The server refused the note with HTTP 400 or 413 |

The rule `server` names a note that the server refused with `400` or `413`. Every other rule names a check of the outbox note rules in [brainmaker(1)](man/brainmaker.md).

The log stays under 256 KiB. A run that takes it past that size cuts it to its newest 128 KiB, at the start of a line.

### State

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

A value that does not exist is `null`. Counts are capped at 100000. No field holds free text: every value is a word from a fixed list, a bounded number, a content hash, or a version. The report therefore holds no client identifier, no client secret, no token, no URL, no path, no note name, no note text, no reason of a rejection, and no error message.

### Report body and sending

The report body has three fields: `schema`, always `1`; `state`, as described above; and `events`, the lines of the run log, oldest first. A report carries at most 200 lines of the run log and at most 64 KiB. The lines that did not fit go with the next report. The client reads the log back before it sends: the file must be a regular file and no symbolic link, a line of more than 512 bytes is skipped, and every line is parsed and checked against the rules above. Only the lines that pass are written into the report, so no byte of the file reaches the network unchecked.

`sync` sends the report after the outbox steps, to [`POST {base}/{diagnostics route}`](#post-basediagnostics-route), with the `sync` token that the run already holds. A run sends no report in these cases:

| Case | What happens |
|---|---|
| The run received no `sync` token | No request. The machine is offline, or has no credential. |
| The last report, or the last try, is younger than 30 minutes | No request. A `link` or an `unlink` that worked cuts this wait to 90 seconds from its end. |
| Another run holds `<root>/.diagnostics.lock` | No request |

On a `2xx` answer, the client writes `<root>/diagnostics.json` through a temporary file and a rename:

```json
{ "last_attempt_at_unix": 1790683200, "last_report_at_unix": 1790683200, "sent_through": "9f86d081884c7d65" }
```

`sent_through` is the `id` of the newest line that the server holds. On any other answer, and on no answer, the client changes `last_attempt_at_unix` and no other value. The lines stay for the next report, and the next try waits 30 minutes too.

## Removal order

The administrator can order the removal of brainmaker from one machine, for example when a person leaves the team, with `admin retire` in [brainmaker(1)](man/brainmaker.md). The order is a signed document that names one client. The server stores it and gives it to that client in place of the content: `GET {base}/{latest hash route}` answers `410 Gone` with the order in the body.

```json
{"order":"remove","client_id":"the-client-id","outbox":"keep","issued_at":1791300000}
```

The order travels in an envelope whose `payload` is that JSON document as a string and whose `signature` is the Ed25519 signature over the payload bytes, as 128 hexadecimal characters, checked against `REMOVAL_KEYS`. The `410 Gone` body carries that envelope under `removal`, beside an `error` string, as shown for [`GET {base}/{latest hash route}`](#get-baselatest-hash-route).

| Field | Rule |
|---|---|
| `order` | `remove`. The client knows no other order. |
| `client_id` | The client that must obey. The client compares it with its own identifier. |
| `outbox` | `keep` leaves `outbox/` in place, with every note in it. `remove` takes it away, sent notes and unsent notes alike. |
| `issued_at` | The time of signing, in seconds since the Unix epoch. A record for the admin. Nothing acts on it. |

The `admin retire --remove-outbox` option writes `outbox` as `remove`; without it the order says `keep`. [brainmaker(1)](man/brainmaker.md) documents the command.

`sync` obeys an order only when all of these are true. Otherwise the content check fails as it does for a server that cannot be reached: the installed content stays, and the run goes on.

| Check | Refusal in the run log |
|---|---|
| A key in `REMOVAL_KEYS` signed the exact bytes of the payload | `content.unreachable`, cause `signature`, status `410` |
| The payload holds the four fields above and no other one | `content.unreachable`, cause `other`, status `410` |
| `order` is `remove`, and `issued_at` is a time between 2000 and 2099 | the same |
| `client_id` is the identifier of this client | the same |

A build with no key in `REMOVAL_KEYS` refuses every order. A content key and a software key sign no order. The order has no end date: a client obeys it at every `sync`, on every machine that still holds its credential. So a client ID that received an order is spent.

When `sync` obeys, it does these steps and nothing after them. It asks no operator name, sends no note, and sends no diagnostic report.

1. It prints `The administrator of this brainmaker ordered its removal from this machine.` to stdout, past `--quiet`.
2. It waits up to 30 seconds for the install lock, so that a run that installs content ends first. When the lock stays held, it removes nothing, prints `Another brainmaker run is installing content, so nothing was removed. The next sync removes brainmaker.`, and exits 0. The hook and the agent are still there, so the next `sync` obeys.
3. It removes what `uninstall` removes, with no question, from the default Claude directory: the skill links, the hook, the `CLAUDE.md` block, and everything under the root. A skill link, a hook, or a block that it cannot remove, such as a block in `CLAUDE.md` that lost one of its two marker lines, stays as it is, and everything else still goes. The hourly LaunchAgent of a Mac stays for step 5. The lines for each path follow `--quiet`.
4. It sends the removal report to `POST {base}/{diagnostics route}/removal`, with the `sync` token that the run holds in memory. A report that fails changes nothing.
5. On a Mac, it deletes `~/Library/LaunchAgents/it.damac.brainmaker.plist`, and then unloads the agent with `launchctl bootout gui/<uid>/it.damac.brainmaker`. This step is the last one that changes anything. The hourly agent is the usual caller of this `sync`, and launchd stops a run when it unloads the agent that started it, so nothing may be left to do. A removal that failed in step 3 never reaches this step: the agent stays, and its next run tries again.
6. It prints `brainmaker is removed from this machine.`, then `A part of brainmaker stays in the Claude directory: <reason>` for each part that step 3 left there, then `The directory <root> stays, with what brainmaker did not remove.` when the root stays, and then how many notes that were never sent stay in the outbox, or went with it. A run that its own agent started can end in step 5, before these lines.

### Removal report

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

The server stores no value that breaks these rules, and a later report must never replace one that says `removed`.

`link` writes both hook commands into one `SessionStart` group, and Claude Code starts the matching hooks of an event in parallel ([hooks documentation](https://code.claude.com/docs/en/hooks.md), section "Hook handler fields"), so both commands start together. In the session start that obeys a removal order, `session-context` waits for `sync` as it does in any session start, then usually finds no content and prints `{}`. It can still print the old content when it reads the files just before the removal deletes them. A Claude session that is already open keeps the hook that it loaded, and the hook fails there too until the session restarts.

The hourly agent of the admin's own Mac runs `self-update` alone, so that machine obeys an order only at a `sync` that a person runs.
