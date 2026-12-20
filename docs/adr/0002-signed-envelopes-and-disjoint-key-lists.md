+++
title = "ADR-0002: Signed envelopes and disjoint key lists"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0002", "signed-envelopes", "signing-keys", "key-lists"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../releasing.md", "0008-signed-content-archives-and-monotonic-sequence.md", "0017-signed-removal-order.md"]
+++

# ADR-0002: Signed envelopes and disjoint key lists

## Context

`brainmaker` replaces its own executable during `self-update`, installs
executable hooks and skills during `sync`, and removes itself on an
administrator's removal order. Relying on TLS alone would make the API host,
any CDN or proxy in front of it, and the backing storage bucket trusted for
code execution on every client machine.

Each of the three operations is also performed by a different party on a
different schedule. Software releases are signed only during a tagged release
workflow, content releases are signed automatically by a deploy host whenever
shared material changes, and removal orders are signed on the administrator's
own machine when a person leaves the team.

## Decision

The trust anchor for software manifests, content releases, and removal orders
is an Ed25519 signature over the exact bytes served on the wire, verified before
the client parses the payload. Each route returns a JSON envelope whose
`payload` field holds the signed document as a JSON string and whose
`signature` field holds the 64-byte Ed25519 signature encoded in hexadecimal.

The trusted public keys are committed in three separate lists in the `signature`
module, each checked through `signature::verify_with`:

- `PUBLIC_KEYS` verifies software manifests (introduced 2026-08-07).
- `CONTENT_KEYS` verifies content releases (added 2026-09-07).
- `REMOVAL_KEYS` verifies removal orders (added 2026-10-06).

Every list holds one 64-character hexadecimal key per line and accepts multiple
keys so a rotation can overlap old and new keys without breaking clients that
have not updated yet. No private key is committed to the repository.

A unit test fails the build if the same key appears in two lists. Every list
fails closed when empty: an empty `PUBLIC_KEYS` refuses all updates, an empty
`CONTENT_KEYS` refuses all content, and an empty `REMOVAL_KEYS` ignores all
removal orders. `brainmaker status` prints all three counts on its `signing`
line. The GitHub release workflow extracts `PUBLIC_KEYS` and `CONTENT_KEYS` as
separate blocks with `sed` and `grep` and fails if either is empty, while
permitting an empty `REMOVAL_KEYS` for deployments that do not enable remote
removal.

## Consequences

Compromising the API host, CDN, or object storage cannot install a modified
binary, replace content, or remove a client. Compromising the deploy host that
publishes content yields only what content publishing already controls, never
software updates or remote removal. Compromising the removal key can uninstall
`brainmaker` from machines, which a fresh install fixes, but cannot execute
arbitrary code or alter content.

The format carries real operational costs. Carrying `payload` as an escaped
JSON string makes the raw HTTP response harder to inspect with `curl`, and any
intermediary proxy that reformats the inner payload string breaks verification
for every client. Maintaining three separate lists means three keys to generate
and rotate, three ways for a misconfigured build to be inert, and a code change
plus release whenever a public key is added or retired.

## Alternatives

Checking a sibling `.sig` route alongside the manifest was rejected because two
separate uploads let a client fetch a new manifest paired with an old signature
during publication. Signing a nested JSON object directly was rejected because
it would require JSON canonicalization inside the security boundary. Encoding
signatures in base64 instead of hexadecimal was rejected to avoid adding a
dependency.

Holding a single shared key list for software, content, and removal was
rejected because it would collapse three distinct trust boundaries into one:
the content deploy host or an administrator's laptop would hold the key able to
replace every executable in the fleet.
