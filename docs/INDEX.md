+++
title = "Documentation index"
kind = "index"
aliases = ["index", "docs", "table-of-contents"]
verified = 2026-12-25
related = ["guide.md", "releasing.md", "server-api.md", "architecture.md", "flow.md", "security.md", "man/brainmaker.md", "man/brainmaker-sign.md", "man/brainmaker.env.md", "adr/INDEX.md", "design/scheduled-agent.md", "design/status-and-agent-health.md"]
+++

# Documentation

Start here to locate the authoritative document for each part of `brainmaker`.
Every file under `docs/` carries TOML frontmatter validated by
`tools/check-docs`.

## Guides

- [User and administrator guide](guide.md) (`guide`, verified 2026-12-25):
  first run, content sync, outbox notes, Claude linking, local uninstall, fleet
  monitoring, diagnostics, and retiring a departed team member's clients.
- [Build and release guide](releasing.md) (`guide`, verified 2026-12-25):
  signing keys and rotation, GitHub secrets, Forgejo CI versus GitHub release
  workflows, release steps, local builds, `tools/make-manifest`,
  `tools/check-store`, `tools/release-notes`, `tools/retry-release`, and
  contributing.

## Manual pages

- [brainmaker(1)](man/brainmaker.md) (`man`, verified 2026-12-25): commands,
  options, `admin` subcommands, outputs, the `status --json` contract, LaunchAgent behavior, environment
  variables, files, and exit status.
- [brainmaker-sign(1)](man/brainmaker-sign.md) (`man`, verified 2026-12-25):
  Ed25519 key generation, software manifest and content release signing,
  envelope verification, and `BRAINMAKER_SIGNING_KEY`.
- [brainmaker.env(5)](man/brainmaker.env.md) (`man`, verified 2026-12-25):
  provisioning file syntax, discovery order, credential and route keys,
  validation rules, environment overrides, and sealing.

## Reference

- [Server HTTP API](server-api.md) (`reference`, verified 2026-12-25): all
  HTTP routes the server must serve, headers, error responses, diagnostic
  report wire schema and fixed word lists, and removal order wire schema.
- [Architecture](architecture.md) (`reference`, verified 2026-12-25): system
  overview, module responsibilities, module graph, trust boundaries, and
  on-disk data model.
- [Runtime flows](flow.md) (`reference`, verified 2026-12-25): ten runtime
  execution paths with sequence diagrams and symbol references.
- [Security](security.md) (`reference`, verified 2026-12-25): trust model,
  sealed store guarantees and limits, trust boundaries, secret handling,
  input validation, size caps, dependency policy, and vulnerability reporting.
- [Architecture Decision Records](adr/INDEX.md) (`index`, verified 2026-12-22):
  numbered decisions (`ADR-0001` through `ADR-0021`) and the ADR template.

## Design proposals

- [Design: the hourly agent on Linux and Windows](design/scheduled-agent.md)
  (`reference`, verified 2026-12-20): unbuilt 2026-09-29 proposal for systemd
  and Windows scheduled agents.
- [Design: machine-readable status, agent health, and bounded log](design/status-and-agent-health.md)
  (`reference`, verified 2026-12-25): partly built 2026-09-29 proposal.
  `status --json` and the bounded `agent.log` are built; the lock fields and
  agent health reporting are not.

## Companion files outside `docs/`

- [README.md](../README.md): one-screen overview, requirements, first steps,
  common `tools/*` commands, and license.
- [AGENTS.md](../AGENTS.md): reading order, fact ownership, hard safety
  invariants, platform traps, testing rules, and update checklist.
- [CHANGELOG.md](../CHANGELOG.md): release history and source of GitHub release
  notes.
- [arch.toml](../arch.toml) and [arch.lock](../arch.lock): `arch` standard
  version, declared deviations, and managed config lockfile.
- [LICENSE](../LICENSE): GNU General Public License v3.0 or later.
