+++
title = "ADR-0014: Outbox push inside sync and upload boundary"
kind = "adr"
status = "accepted"
date = 2026-09-30
aliases = ["adr-0014", "outbox-push", "upload-boundary", "whoami-operator"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../flow.md", "../man/brainmaker.md", "0013-advisory-run-locks-and-swap-recovery.md", "0016-client-pushed-structured-diagnostics.md"]
+++

# ADR-0014: Outbox push inside sync and upload boundary

## Context

Only `link` writes the hook and the LaunchAgent, and a linked Mac never runs `link` again. Push must therefore reach every linked Mac with the next `self-update`, within an hour, with no second `link`.

Push is the first path from the disk to the network. A symbolic link in the outbox could otherwise send any file that the user can read. The name on a note must not come from the note, its file name, or a header.

## Decision

Push is code inside `sync`, in `outbox`, and `sync` creates `outbox/` with mode `0700` when it is missing, for the same reason. `commands::sync` keeps the result of the content step, runs the outbox steps, and then returns that result. The outbox steps are `whoami`, then push, and they run only when this run received a `sync` token, which proves that the issuer answered. A failed content step does not stop them, because the server that has no content to serve can still take a note. Each of their failures is a notice. Push makes no request at all when no note is ready.

Push holds `.outbox.lock` without waiting, and a run that finds it held sends nothing. It records its last success in `push.json`, never in `state.json`. `sync` is the only writer of `state.json`, under `.lock`, and a second writer under another lock could lose an update.

Push reads each entry with `symlink_metadata`, refuses a link and anything that is not a regular file, and checks that the file it opens is the file it checked. It then applies the name rule, the 64 KiB cap, UTF-8, and the frontmatter rules that the server applies. A file that changed in the last 60 seconds waits, so a note that Claude is still writing never leaves half written. A file that fails a check moves to `rejected/` with its reason, and a name that is taken there gets a number. A link moves as a link, and the file it names stays where it is.

`sync` asks `whoami` with its `sync` token and writes the answer to `operator`, so a correction on the server reaches every machine at its next sync with no new package. An answer of `null` deletes the file, and a failure leaves it as it is. The file is a convenience for Claude, never a security control. `session-context` reads it, and a file that someone edited into another shape reads as no name.

## Consequences

The `SessionStart` hook gives `sync` 60 seconds, and push shares them. A run that the timeout stops loses nothing: the server answers a note that it already holds as a duplicate, and the next run moves the file to `sent/`. A run that finds `.outbox.lock` held sends nothing.

A note with a symbolic link, a bad name, more than 64 KiB, invalid UTF-8, or bad frontmatter moves to `rejected/` with its reason. A note changed in the last 60 seconds waits for a later run. The operator name comes from the server, and an edited operator file reads as no name.

## Alternatives

Putting push only in `link` was rejected because a linked Mac never runs `link` again, so push would never reach it without a second `link`. Recording push success in `state.json` was rejected because `sync` is the only writer of `state.json` under `.lock`, and a second writer under another lock could lose an update.
