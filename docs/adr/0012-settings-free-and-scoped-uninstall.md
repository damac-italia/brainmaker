+++
title = "ADR-0012: Settings-free and scoped uninstall"
kind = "adr"
status = "accepted"
date = 2026-09-28
aliases = ["adr-0012", "uninstall", "settings-free-uninstall", "scoped-uninstall"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../flow.md", "../man/brainmaker.md", "0010-root-binary-copy-and-whole-file-claude-bridge.md"]
+++

# ADR-0012: Settings-free and scoped uninstall

## Context

Every command other than `uninstall` runs `Config::load` first. `uninstall` must work where the sealed store no longer opens, for example after a switch between a release build and a local one, whose compiled-in keys differ. Loading settings could also import a provisioning file, which would write a store only for `uninstall` to remove it.

A wrong `--dir` must not damage another install. `link` marks the hook and the `CLAUDE.md` block with `brainmaker-link`, not with the root they serve, so removing them on behalf of a wrong `--dir` would cut off a real install elsewhere. A user may also keep files under the root, and a note in the outbox exists nowhere else.

## Decision

`uninstall` builds a `Layout` from `--dir` alone and reads no settings. `Layout` is the part of `Config` that names the root and the paths under it, and `Config` answers each of its path methods through its `Layout`, so the two cannot disagree on where a file lives. The parser refuses `--config`, `--keep-config`, and `--url` with `uninstall`, rather than accept flags that would do nothing.

`uninstall` leaves `outbox/`, with every note in it, sent or not, and prints how many notes were never sent. The root then stays too. A note is the operator's work, and one that was never sent exists nowhere else.

A root is recognized when it holds a `state.json` that parses as the state `sync` writes, or a `confidential/config.enc` that starts with the sealed header. `uninstall` then removes the paths that `brainmaker` writes, by name, and removes `bin/`, `confidential/`, and the root only when each one is empty. A file of the user's under the root survives, and so does every directory that holds it. A symbolic link goes, and the target it names stays; a root that is itself a link loses the link.

A root that exists but is not recognized stops the run before anything changes, the bridge in `~/.claude` included. A root that does not exist carries no such risk, and the bridge still goes. The two marks go last. A run that stops part-way keeps them, so the next run still recognizes the root and finishes.

## Consequences

`uninstall` holds no credential, so it cannot revoke the client on the server. The client stays valid until an administrator revokes it.

A root whose `state.json` is corrupt and whose store is missing is not recognized, and is removed by hand. User files under the root survive, and `outbox/` and the root stay with the count of notes never sent.

## Alternatives

Loading settings in `uninstall` was rejected because the sealed store may no longer open and an import could write a store only for `uninstall` to remove it. Removing the bridge unconditionally was rejected because the marks do not name their root, so a wrong `--dir` would cut off a real install elsewhere. Removing the whole root recursively was rejected because a file of the user's under the root must survive.
