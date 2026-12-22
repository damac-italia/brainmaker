+++
title = "ADR-0021: Session context waits for sync"
kind = "adr"
status = "accepted"
date = 2026-12-22
aliases = ["adr-0021", "session-context-wait", "session-lock"]
verified = 2026-12-22
related = ["INDEX.md", "../architecture.md", "../flow.md", "../man/brainmaker.md", "0013-advisory-run-locks-and-swap-recovery.md", "0020-skill-links-follow-the-content.md"]
+++

# ADR-0021: Session context waits for sync

## Context

Claude Code starts the matching hooks of an event in parallel. Its hooks
documentation says, "When an event fires, its matching hooks run in parallel."
(<https://code.claude.com/docs/en/hooks.md>, section "Hook handler fields", read
on 2026-12-22). It promises no order inside one array, and `link` writes the
`sync` and `session-context` commands into one `SessionStart` group.

Because both commands start together, a new briefing, operator name, or
rejected note that `sync` writes reached Claude one session late. A read
between the two renames of the content swap also found no `content/`. The
install lock `.lock` covers only the install, not the request before it or the
outbox steps after it.

## Decision

`commands::sync::sync_command` takes a shared lock on `<root>/.session.lock`
through `lock::share` before the content step. It tries once, never waits, and
ignores an error. Several `sync` runs can share the lock. It keeps the lock
over the content step, the skills step, and the outbox steps, and releases it
before the diagnostic report and the software check. When the content step
returns a removal order, it releases the lock before it obeys the order.

`session-context` calls `link::wait_for_sync` (in `link::context`), which
calls `lock::wait_for_shared`, before it reads any file. It looks for up to
500 ms (`SYNC_GRACE`) for a `sync` that holds the lock. When it sees one, it
goes on as soon as no `sync` holds it. It waits at most 10 seconds in total
(`SYNC_WAIT`), because the hook entry stops it after 15 seconds. When that
limit passes, or when the lock file cannot be opened, it reads the files that
are there. The wait never makes it fail. It creates neither the root directory
nor the lock file.

In the session start that obeys a removal order, `session-context` waits as
well, then usually finds no content and prints `{}`. It can still print the
old content when it reads the files just before the removal deletes them.

`link` keeps writing both commands into one `SessionStart` group, and the hook
itself does not change. `uninstall` removes `.session.lock` too, which makes
six lock files.

## Consequences

With no `sync` running, `session-context` takes 500 ms longer. Claude waits for
`sync` itself in the same session start, so waiting for a running `sync` adds
nothing to it.

- `SYNC_GRACE` and `SYNC_WAIT` together must stay below the 15 seconds of the
  `session-context` hook entry in `src/link/settings.rs`.
- A `sync` that runs longer than 10 seconds still gives Claude an old context.
- `lock::share` tries once, so a `sync` that meets the instant exclusive try
  of a waiting `session-context` runs without the lock, and that session can
  read an old context.

## Alternatives

One combined hook command that runs `sync` and then `session-context` would
need a second `link`, which installed machines never run. It would also lose
the whole context when `sync` passes its timeout.

Waiting on the install lock `.lock` was rejected because it covers only the
install, not the request before it or the outbox steps after it.
