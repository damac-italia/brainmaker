+++
title = "Architecture Decision Records"
kind = "index"
aliases = ["adr", "adrs", "decisions"]
verified = 2026-12-22
related = ["../INDEX.md", "../architecture.md", "0000-template.md"]
+++

# Architecture Decision Records

Every durable architectural decision in `brainmaker` is recorded here as a
numbered ADR, ordered chronologically by the date the decision entered the
repository. Copy [0000-template.md](0000-template.md) when recording a new
decision, and mark superseded decisions rather than editing their history.

| ID | Title | Status | Date |
|---|---|---|---|
| [ADR-0001](0001-no-compiled-endpoints-and-tls-base-urls.md) | No compiled endpoints and TLS base URLs | accepted | 2026-08-07 |
| [ADR-0002](0002-signed-envelopes-and-disjoint-key-lists.md) | Signed envelopes and disjoint key lists | accepted | 2026-08-07 |
| [ADR-0003](0003-machine-bound-sealed-configuration-store.md) | Machine-bound sealed configuration store | accepted | 2026-08-07 |
| [ADR-0004](0004-client-credentials-token-exchange.md) | Client-credentials token exchange | accepted | 2026-08-07 |
| [ADR-0005](0005-atomic-directory-swap-and-state-commit.md) | Atomic directory swap and state commit | accepted | 2026-08-07 |
| [ADR-0006](0006-version-comparison-and-static-release-builds.md) | Version comparison and static release builds | accepted | 2026-08-07 |
| [ADR-0007](0007-hand-written-cli-parser-and-strict-options.md) | Hand-written CLI parser and strict options | accepted | 2026-08-07 |
| [ADR-0008](0008-signed-content-archives-and-monotonic-sequence.md) | Signed content archives and monotonic sequence | accepted | 2026-09-07 |
| [ADR-0009](0009-offline-tolerance-and-first-run-provisioning-search.md) | Offline tolerance and first-run provisioning search | accepted | 2026-09-07 |
| [ADR-0010](0010-root-binary-copy-and-whole-file-claude-bridge.md) | Root binary copy and whole-file Claude bridge | accepted | 2026-09-07 |
| [ADR-0011](0011-hourly-macos-launchagent.md) | Hourly macOS LaunchAgent | accepted | 2026-09-28 |
| [ADR-0012](0012-settings-free-and-scoped-uninstall.md) | Settings-free and scoped uninstall | accepted | 2026-09-28 |
| [ADR-0013](0013-advisory-run-locks-and-swap-recovery.md) | Advisory run locks and swap recovery | accepted | 2026-09-28 |
| [ADR-0014](0014-outbox-push-inside-sync-and-upload-boundary.md) | Outbox push inside sync and upload boundary | accepted | 2026-09-30 |
| [ADR-0015](0015-single-binary-admin-commands-and-issuer-role-check.md) | Single-binary admin commands and issuer role check | accepted | 2026-09-30 |
| [ADR-0016](0016-client-pushed-structured-diagnostics.md) | Client-pushed structured diagnostics | accepted | 2026-10-05 |
| [ADR-0017](0017-signed-removal-order.md) | Signed removal order | accepted | 2026-10-06 |
| [ADR-0018](0018-minimal-dependency-set-and-arch-crate-deviation.md) | Minimal dependency set and arch crate deviation | accepted | 2026-12-20 |
| [ADR-0019](0019-forgejo-development-and-github-only-releases.md) | Forgejo development and GitHub-only releases | accepted | 2026-12-20 |
| [ADR-0020](0020-skill-links-follow-the-content.md) | Skill links follow the content | accepted | 2026-12-22 |
| [ADR-0021](0021-session-context-waits-for-sync.md) | Session context waits for sync | accepted | 2026-12-22 |
