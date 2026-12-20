+++
title = "ADR-0011: Hourly macOS LaunchAgent"
kind = "adr"
status = "accepted"
date = 2026-09-28
aliases = ["adr-0011", "macos-launchagent", "hourly-agent", "scheduled-update"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../flow.md", "../man/brainmaker.md", "0010-root-binary-copy-and-whole-file-claude-bridge.md"]
+++

# ADR-0011: Hourly macOS LaunchAgent

## Context

The `SessionStart` hook only syncs, and it never installs a binary. A Mac therefore stayed on its version until someone ran `self-update`, and a Mac that started no session kept old content. The installer already runs `link` and has no step of its own for the agent.

## Decision

On macOS, `link` writes a LaunchAgent that runs `self-update` and then `sync` through `/bin/sh` at minute 0 of every hour and at each login. `;` joins the two commands, so a failed update never holds the content back. The agent runs the same copy under the root that the hook runs, and writes its output to `<root>/agent.log`, one date line per run and any errors. The admin's agent runs `self-update` alone, because no Claude on that Mac reads the content.

The agent is part of the bridge. `link` writes it, and `unlink` and `uninstall` remove it before the program copy goes, so no hourly run starts a file that is gone.

The agent belongs to the account, as `~/.claude` does. `--claude-dir` names another Claude directory, which is a test or a second setup, so `Agents::resolve` then returns no agent unless `--agent-dir` names where it goes, and an agent in a named directory is never loaded. Without this rule, the installer's dry run would leave a real agent that synced a throwaway root every hour.

A `launchctl` failure is a notice, not an error: the property list is in place, and launchd loads it at the next login. An SSH session, which has no GUI domain, is the usual cause. Tests on macOS check the rendered property list with `plutil -lint`.

## Consequences

A promoted build reaches every linked Mac within an hour, with no person to stop it. The five `self-update` controls are the only gate, so the signing key decides what every Mac runs. Only macOS has launchd; Windows and Linux keep the hook as their only trigger. A failed update does not hold back the sync that follows it.

## Alternatives

Keeping the `SessionStart` hook as the only trigger was rejected because the hook only syncs and never installs a binary, so a Mac stayed on its version until someone ran `self-update`, and a Mac that started no session kept old content.

Running `sync` in the admin's agent was rejected because no Claude on that Mac reads the content.
