+++
title = "ADR-0008: Signed content archives and monotonic sequence"
kind = "adr"
status = "accepted"
date = 2026-09-07
aliases = ["adr-0008", "content-signing", "content-sequence", "replay-protection"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../server-api.md", "../man/brainmaker-sign.md", "0002-signed-envelopes-and-disjoint-key-lists.md"]
+++

# ADR-0008: Signed content archives and monotonic sequence

## Context

The content archive that `sync` installs is not inert data. It ships a `.claude`
directory with instructions, skills, and executable scripts that `link` exposes
to every Claude session. Before content signing was added, TLS alone vouched
for `content/latest` and the downloaded zip archive.

Even with a signature, Ed25519 proves who signed a release rather than when it
was signed. Without an ordering check, a compromised server could replay any
previously signed content release and force clients back to an older version.

## Decision

`sync` reads `content/latest` as a signed envelope verified against
`signature::CONTENT_KEYS` over the served bytes before parsing the payload
(introduced 2026-09-07). The client takes the content hash, byte size, SHA-256
digest, and sequence from the signed payload, never from an unsigned sibling
`hash` field. After downloading the archive, `sync` verifies that the file is
non-empty, within the 512 MiB cap, and matches both the signed size and the
signed SHA-256 before `archive::extract` opens it. Extraction still enforces
path containment, symlink rejection, permission stripping, and entry/total size
caps.

To prevent rollback replays, each signed content payload carries a monotonic
integer `sequence` (added 2026-09-29), which `brainmaker-sign sign-content`
sets to the Unix timestamp of signing unless an explicit sequence is supplied.
`state.json` records the installed release's sequence.

When the offered hash differs from the installed hash, `sync::check_order`
passes only if no sequence is currently installed or if the offered sequence is
strictly greater than the installed sequence. An equal, lower, or missing
sequence fails the run with exit code `1` and leaves `content/` unchanged.
`sync` runs this check twice: once before taking the install lock and again
against the freshly read `state.json` after taking the lock, so a waiting run
cannot overwrite a newer install performed during the wait. Reinstalling the
already-installed hash (for example when `content/` was deleted) is permitted
regardless of sequence and records the higher of the two sequences. Passing
`--force` skips the sequence check for a deliberate single-machine rollback and
records the older sequence.

## Consequences

Neither the API host nor its storage backend can alter a content archive, pair
a signed metadata record with a different archive hash, or replay an older
signed release to downgrade clients.

Two operational constraints follow. First, a legacy `state.json` written before
sequence tracking has no recorded sequence and accepts any signed release until
it installs one carrying a sequence. Second, rolling an entire fleet back to an
older content archive requires signing that archive again so it receives a new,
higher sequence number.

## Alternatives

Trusting TLS plus extractor safety checks was rejected because a compromised
content host or bucket could ship malicious instructions and scripts into
`~/.claude`. Reading the archive hash from an unsigned field beside the
signature was rejected because the server could point clients at an archive
other than the one signed.
