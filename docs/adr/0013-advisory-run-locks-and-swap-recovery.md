+++
title = "ADR-0013: Advisory run locks and swap recovery"
kind = "adr"
status = "accepted"
date = 2026-09-28
aliases = ["adr-0013", "run-locks", "busy-root", "swap-recovery"]
verified = 2026-12-22
related = ["INDEX.md", "../architecture.md", "../flow.md", "0005-atomic-directory-swap-and-state-commit.md", "0014-outbox-push-inside-sync-and-upload-boundary.md"]
+++

# ADR-0013: Advisory run locks and swap recovery

## Context

The `SessionStart` hook and the hourly LaunchAgent both run `sync`, and nothing orders them. Several Claude sessions can also start together. Every run uses the same `.staging/`, `.trash/`, and `.download.zip`, and clears them before and after its own install. Without a lock, a second run deletes the `.staging/` that the first run is still filling. The first run then swaps a partial directory into `content/` and writes the release hash to `state.json`, and every later `sync` reports that content as up to date.

A run killed between the two renames of the swap also leaves the old content in `.trash/` and no `content/`.

## Decision

`sync` takes an exclusive lock on `.lock` before it downloads, and holds it until the install ends. `self-update` takes a second lock, on `.update.lock`, while it replaces the program. The two are separate files, so a long content download does not delay a software update, and the reverse. Push takes a third, `.outbox.lock`, and does not wait for it. The diagnostic report takes a fourth, `.diagnostics.lock`, in the same way. The operating system drops a lock when its process ends, including when the process is killed, so no stale lock remains.

A run that finds the lock held waits up to 30 seconds. When the holder installed the release in that time, `sync` reads `state.json` again and reports the content as up to date. When the lock is still held after 30 seconds, and content is installed, `sync` returns `Outcome::Busy`. `commands::sync` prints two `notice:` lines to stderr and exits 0, as it does for an unreachable server, and `--quiet` hides them. With nothing installed, or with `--force`, `sync` exits 1, because there is nothing to fall back on. A `self-update` that finds its lock held for 30 seconds exits 1.

`sync` also restores content that a killed run stranded. When `sync` starts and finds `content/` missing and `.trash/` present, it takes the lock without waiting and renames `.trash/` to `content/`. If another run holds the lock, that run may be inside its own swap, so `sync` leaves `.trash/` alone.

Since 2026-12-22, `sync` repeats that restore once it holds the lock, before it reads `state.json` again. The run that held the lock may have been killed inside its swap, and the waiting run used to delete `.trash/` as a leftover. A restore that fails under the lock ends the run with its error. No run deletes `.trash/` while `content/` is missing.

The lock is `File::try_lock` from the standard library, which is stable since Rust 1.89. `Cargo.toml` declares `rust-version = "1.100"`, and `rust-toolchain.toml` pins the compiler to 1.100.1. The lock is released explicitly when its holder drops it, because a child process that another thread starts keeps a copy of the open file for a moment, and the lock stayed with it.

## Consequences

A run that finds the lock held for 30 seconds installs nothing, so the update arrives with the next run. The lock is advisory. It orders `brainmaker` runs only, and `uninstall` takes no lock.

Separate lock files let a long content download and a software update proceed without delaying each other, while push and the diagnostic report take their locks without waiting. A busy root is a notice with exit 0 when content is installed, and an error with exit 1 when nothing is installed or `--force` asks for a download. A killed run between the two renames loses nothing because the next `sync` restores `.trash/`.
