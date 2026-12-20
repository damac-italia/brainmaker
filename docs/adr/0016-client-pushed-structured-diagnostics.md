+++
title = "ADR-0016: Client-pushed structured diagnostics"
kind = "adr"
status = "accepted"
date = 2026-10-05
aliases = ["adr-0016", "diagnostics-report", "run-log", "admin-diagnose"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../server-api.md", "../man/brainmaker.md", "0014-outbox-push-inside-sync-and-upload-boundary.md", "0015-single-binary-admin-commands-and-issuer-role-check.md"]
+++

# ADR-0016: Client-pushed structured diagnostics

## Context

Two operators synced on every run and sent no note, and the server could not say why. Each cause was on the machine: the program was too old, `link` never connected Claude, every note broke a rule, or no note was written. The admin had to ask each operator for the output of `status` and `push`.

A log line is the natural home of an error message, and an error message of this program can name a URL, a path, and words that a server chose. The reason beside a rejected note quotes the note. None of that may leave the machine.

## Decision

The client sends a diagnostic report: its state, and the new lines of a run log that it keeps under the root. It rides on `sync`, as push does, for the same reason: a linked machine never runs `link` again, and code inside `sync` reaches it with the next `self-update`. The client decides what the report holds. The server has no route that asks for one, and nothing in its answer changes what this program does: the client reads the status of the answer and no field of its body. The interval, the size, and the content are constants of this binary. A server that could ask a client for data, or name what a client runs, would be a way to run commands on every laptop, and this design has none.

The report goes with the `sync` token that the run already holds. A scope of its own would need a change at the issuer for every client, and the client that an admin most needs to see is the one whose issuer settings are wrong. The cost is small: a `sync` token can now write a bounded report about its own client, which the admin alone reads. `sync` sends the report after the outbox steps, at most once in 30 minutes, and only when the run received a `sync` token. A report that fails prints nothing and changes no exit code. It takes `.diagnostics.lock` without waiting, and it has 10 seconds in all, because it shares the 60 seconds of the `SessionStart` hook. The installer runs `sync` and then `link`, so the first report of a machine says that the hook is absent. A `link` or an `unlink` that worked therefore cuts the wait for the next report to 90 seconds. The wait is not zero: on macOS, `link` loads the hourly agent, which runs `sync` at once, and the server refuses a second report of one client inside a minute.

No field of a report holds free text. A value is a word from a fixed list, a bounded number, a content hash of 8 hexadecimal characters, or a version of digits and dots. A step that failed is named by a `Code` and a `Cause`, and a note that was refused by a `Rule`. The types make it so: an `Event` holds enums, and its two strings pass a rule before they enter it. Each module has a type for its errors, and `cause::of` reads the word from that type, through every error around it. Its matches have no wildcard, so a new error that a step can end with does not compile until somebody decides its cause. A failure with no word of its own reads as `other`, and the text of the error stays on the machine.

The run log is a file, and a file can be replaced, as a note can. The report never sends its bytes. `diagnostics::run_log::read_log` refuses a symbolic link, parses each line into an `Event`, and checks every value, and the report is written from the events that passed. A line that someone else wrote into the file, with whatever text, is not sent.

`admin diagnose` joins two sources: the fleet view, which holds what the server saw of a client, and the diagnostics that the client sent. `admin::findings` turns them into sentences: the hook is absent, every note broke a rule, no note was written, the client is too old. The command prints the values too, so the admin can check each sentence against them. The diagnostics have a route of their own. The fleet view and the sync log keep their shape, because the admin commands of an earlier version refuse a field that they do not know.

## Consequences

The admin sees a machine as it was at its last report, not as it is now, and a client older than the report sends none. `admin diagnose` then falls back on what the server saw: the version in the `User-Agent` of the last sync. The admin reads `content.unreachable  http  HTTP 503`, and not the sentence that the operator would see. The words were chosen to tell the causes apart, and a new cause needs a new word on both sides.

A report has a 30-minute interval, a 10-second budget inside the 60 seconds of the `SessionStart` hook, and a 90-second wait after a working `link` or `unlink`. A failed report is silent and changes no exit code, and a line written into the run log by someone else is never sent.

## Alternatives

A route that asks a client for a report was rejected because a server that could ask a client for data, or name what a client runs, would be a way to run commands on every laptop. A scope of its own for the report was rejected because it would need a change at the issuer for every client, and the client that an admin most needs to see is the one whose issuer settings are wrong. Adding diagnostics fields to the fleet view or the sync log was rejected because admin commands of an earlier version refuse a field that they do not know.
