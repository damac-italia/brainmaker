+++
title = "ADR-0017: Signed removal order"
kind = "adr"
status = "accepted"
date = 2026-10-06
aliases = ["adr-0017", "removal-order", "admin-retire", "remote-uninstall"]
verified = 2026-12-25
related = ["INDEX.md", "../architecture.md", "../security.md", "../server-api.md", "../flow.md", "../man/brainmaker.md", "0002-signed-envelopes-and-disjoint-key-lists.md", "0012-settings-free-and-scoped-uninstall.md", "0016-client-pushed-structured-diagnostics.md"]
+++

# ADR-0017: Signed removal order

## Context

When a person leaves the team, synced content remains on their machine.
Revoking their OAuth2 client at the issuer does not remove local files, because
a rejected credential looks like an unreachable server and `sync` keeps the
installed content intact. Running `uninstall` required physical access or the
departed user's cooperation.

At the same time, `brainmaker` deliberately refuses to take commands from the
server. Letting the API host tell clients what to run or delete would turn a
server compromise into remote control over every operator laptop.

## Decision

The signed removal order is the one action `brainmaker` performs on another
party's word, and that party is the administrator holding a removal signing
key, never the server.

An administrator runs `brainmaker admin retire <operator>` (or `--client <id>`).
`removal::Signer` loads the private key from `~/.brainmaker/removal-signing.key`
(or `--key`), signs a probe and verifies it against `signature::REMOVAL_KEYS`
in the running binary so a mismatched key fails before anything changes, asks
the administrator to confirm the target clients by name unless `--yes` is
given, signs one order per client, and uploads each order with the
administrator's `outbox:read` token. The command never uses the deploy host's
`publish` credential, and `removal::Signer` never prints, logs, writes, or
transmits the private key.

The server retires the client immediately, stops serving it content, and
returns the stored order inside the `410 Gone` body of `content/latest`.
Riding on `content/latest` adds no extra request, intercepts `sync` before any
content download, and causes older clients to treat `410` as a failed check
until they update.

`removal::read` verifies the Ed25519 signature over the exact served bytes
against `REMOVAL_KEYS` before parsing, rejects any unknown JSON field, requires
`order = "remove"`, requires `issued_at` between years 2000 and 2099, and
requires the signed `client_id` to equal the local client's identifier. A
client with no credentials or an empty `REMOVAL_KEYS` obeys no order. A failed
check leaves content untouched, logs the failure with status `410` and a typed
`Cause` (`signature` on bad signature), and exits `0`.

A valid order invokes the same scoped removal logic as `uninstall` and nothing
else. Its only configurable choice is `outbox` (`keep` or `remove`), chosen by
`--remove-outbox` inside the signed payload, because retaining or wiping a
departed user's unsent notes is an administrative decision while manual
`uninstall` always keeps the outbox. `removal::obey` waits up to 30 seconds for
the install lock (deferring to the next `sync` if still held) and releases the
lock before deleting files. A piece of the bridge in `~/.claude` that cannot be
changed, such as a damaged block in `CLAUDE.md`, stays as it is and does not
stop an ordered removal (added 2026-12-25): nobody is there to repair the file, and
the content must go. Manual `uninstall` still stops there. The report then says
`removed`, and `sync` prints which file stayed. It prints what it removed even when `--quiet` is
set, sends a fixed-word removal report using the in-memory `sync` token while
ignoring the server's response body, and on macOS deletes and unloads the
LaunchAgent last so `launchd` does not terminate the process mid-removal.

Orders carry no expiration date and no replay guard because a removed client
retains no local state. A client ID that received an order is permanently
spent: the server refuses to restore it, and a returning team member receives a
new client credential.

## Consequences

Administrators can clear `brainmaker` and its synced content from a departed
team member's machine on the next sync without trusting the server to forge
orders, and can track completion through `admin diagnose`. Two secrets held by
the administrator are required together: the local removal key and an
`outbox:read` credential.

Important limits and operational requirements apply:

- Operators must retire in three steps: run `admin retire`, wait for the
  removal report in `admin diagnose`, and only then revoke the client at the
  issuer. Revoking first prevents the client from authenticating to receive the
  order.
- Machines that never start a Claude session and have no hourly agent (Linux
  and Windows have none) never contact the server. The administrator's own Mac
  schedules `self-update` alone and obeys an order only on a manual `sync`.
- Any manual copy of `content/` or external copy of the binary outside the
  managed root remains on disk; treat distributed content as known to anyone
  who received it.
- Concurrent runs obeying the same order tolerate already-removed paths, and
  the server preserves a `removed` outcome once reported.
- Because the removal key sits on the administrator's machine and is not
  removed by `uninstall`, rotate `REMOVAL_KEYS` whenever the administrator who
  holds it leaves.

## Alternatives

Letting the server send an unsigned retirement flag was rejected because a
compromised server could wipe every client in the fleet. Signing removal orders
with `PUBLIC_KEYS` or `CONTENT_KEYS` was rejected because it would put the
software key on a laptop or let the content deploy host remove clients. Letting
the deploy host store orders with `publish` was rejected because content
publishing has no role in offboarding users. Putting a generic remote-command
payload in the order was rejected to keep the capability strictly bounded to
`uninstall`.
