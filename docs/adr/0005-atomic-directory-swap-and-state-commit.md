+++
title = "ADR-0005: Atomic directory swap and state commit"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0005", "atomic-swap", "state-json-order", "directory-swap"]
verified = 2026-12-22
related = ["INDEX.md", "../architecture.md", "../flow.md", "0013-advisory-run-locks-and-swap-recovery.md"]
+++

# ADR-0005: Atomic directory swap and state commit

## Context

`sync` installs a content release into `content/` under the root, staging the download before it becomes visible. A run that stops part-way must not leave a partial content directory in place, and `state.json` records the hash of the installed release.

## Decision

`sync::swap` renames `content/` to `.trash/`, then renames `.staging/` to `content/`. The window in which `content/` does not exist is one rename long. A failure on the second rename restores the old directory.

Since 2026-12-22, `sync` never deletes `.trash/` while `content/` is missing. The restore can fail as the rename did, and `.trash/` is then the last copy of the content. [ADR-0013](0013-advisory-run-locks-and-swap-recovery.md) describes how the next run puts it back.

`state.json` is written after the swap. A hash in `state.json` therefore always describes the content on disk.

## Consequences

A crash before the `state.json` write leaves a stale hash, which causes one extra download on the next run rather than a wrong claim. `.staging` must sit on the same filesystem as `content/`, which is why both live under the same root.
