+++
title = "ADR-0015: Single-binary admin commands and issuer role check"
kind = "adr"
status = "accepted"
date = 2026-09-30
aliases = ["adr-0015", "admin-commands", "issuer-role-check", "single-binary"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../server-api.md", "../man/brainmaker.md", "0011-hourly-macos-launchagent.md", "0016-client-pushed-structured-diagnostics.md"]
+++

# ADR-0015: Single-binary admin commands and issuer role check

## Context

The admin commands could live in a second binary, but the crate has no library target, so a second binary would have to include `config`, `auth`, `remote`, and more by path. The admin installs from a package into `~/.brainmaker`, like everyone else, and the installer runs `link`. The bridge would put the operator briefing in front of the admin's Claude. Before the role check, the admin's copy had a root of its own and a manual install, and "never run `link` there" was a sentence in the documents.

## Decision

`brainmaker admin pull-outbox`, `admin status`, `admin syncs`, `admin diagnose`, and `admin retire` are commands of this binary, not of a second one. The server enforces what a token may read, so the commands grant nothing by themselves. The admin's credential holds `sync` and `outbox:read`: `sync` lets it run `self-update`, and `outbox:read` lets it read the notes and the fleet, and store a removal order.

`link` first asks the issuer for an `outbox:read` token and, when it gets one, for an `outbox:write` token. A credential that reads the outbox and cannot send notes is the admin's: `link` connects nothing to Claude, removes any piece of the bridge that an earlier run wrote, and writes an agent that runs `self-update` alone. Every other credential gets the bridge, one with both scopes included. The issuer is the only authority on the role, so a new admin needs no new client code and no marker on the disk. A check that gets no clear answer, such as a timeout, stops `link` before it writes anything, because a guess could connect the admin's Claude.

`pull-outbox` never replaces a file, and it acknowledges only the notes that are on disk. It always writes `author` and `review_flags` from the server's values, so the operator can neither choose the name on a note nor clear a flag. A note that cannot be written stays on the server for the next run.

The admin commands print the client IDs that the server reports. That is the one exception to the rule against printing a client identifier, and the credential of the machine that runs them is never printed.

## Consequences

`link` now needs the issuer, where it needed no network before, and an operator's `link` asks for one token that the issuer refuses. The installer runs `sync` just before `link`, so the issuer is reachable at that moment anyway. A check with no clear answer stops `link` with nothing changed, so a guess never connects the admin's Claude.

Every laptop carries code that only the admin runs. It is small, and it does nothing without a credential that holds `outbox:read`. The server enforces what a token may read, and `pull-outbox` keeps server-owned values for `author` and `review_flags`.

## Alternatives

A second admin binary was rejected because the crate has no library target, so a second binary would have to include `config`, `auth`, `remote`, and more by path. A marker on disk or a manual admin root was rejected because the issuer is the only authority on the role, so a new admin needs no new client code and no marker on the disk. Guessing the role when the issuer gives no clear answer was rejected because a guess could connect the admin's Claude.
