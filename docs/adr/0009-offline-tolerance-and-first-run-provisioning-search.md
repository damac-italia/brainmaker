+++
title = "ADR-0009: Offline tolerance and first-run provisioning search"
kind = "adr"
status = "accepted"
date = 2026-09-07
aliases = ["adr-0009", "offline-tolerance", "first-run-search", "absolute-dir"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../man/brainmaker.md", "../man/brainmaker.env.md"]
+++

# ADR-0009: Offline tolerance and first-run provisioning search

## Context

`sync` runs from the `SessionStart` hook at the start of every Claude session, and a laptop is often offline. The hook runs `sync` inside whatever project the user has open. A `brainmaker.env` committed to some unrelated repository would otherwise be imported over the sealed settings, and then deleted, on the first session opened in that directory.

Every path derived from the root outlives the working directory: the skill symbolic links under `~/.claude/skills`, the hook command, and the `--dir` inside it. A relative root would put a relative path into all three, and each would then resolve against whatever directory the next session happened to start in.

## Decision

When `remote::latest_release` fails and `state.json` names a hash whose `content/` is a directory, `sync` returns `Outcome::Unreachable` instead of the error. `commands::sync` prints two `notice:` lines to stderr and exits 0, so the session starts with the content it already had. With nothing installed there is nothing to fall back on, and `--force` asks for a download, so both return the error and exit 1. `status` takes the same view for a different reason: it changes nothing, so an unreachable server is a value to print rather than a reason to exit. It prints `latest    <unknown>` and `state     cannot check: <reason>`.

`provision::find` takes a `provisioned` flag, which `Config::load` sets from whether `config.enc` already exists. While it is true, step 4 of the search, the working directory, is skipped entirely. Steps 1 to 3 still run, so `--config`, `$BRAINMAKER_CONFIG`, and a file beside the binary can still change the endpoints later.

`Config::load` passes `--dir` through `std::path::absolute`, so a relative `--dir` becomes absolute before anything is written.

## Consequences

A machine that cannot reach the server for weeks reports success every session, and only the stderr notice says the content is not fresh. `--quiet`, which the hook passes, hides it.

Dropping a file into the working directory works once and then stops working, which is surprising if you do not know the rule. Making `--dir` absolute keeps the skill symbolic links, the hook command, and its `--dir` valid when the next session starts in another directory.

## Alternatives

Returning an error when the server cannot be reached was rejected because the hook runs at the start of every session on a laptop that is often offline, and the installed content is a valid fallback. The exceptions keep the fallback honest.

Searching the working directory on every run was rejected because a `brainmaker.env` committed to an unrelated repository would be imported over the sealed settings, and then deleted, on the first session opened in that directory.
