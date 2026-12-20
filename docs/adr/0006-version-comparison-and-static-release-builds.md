+++
title = "ADR-0006: Version comparison and static release builds"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0006", "version-comparison", "release-profile", "musl-build"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../releasing.md", "../man/brainmaker.md"]
+++

# ADR-0006: Version comparison and static release builds

## Context

`brainmaker` checks for a newer build and runs at the start of every Claude session. Version strings arrive from the network, and a comparison rule must not start an update loop or install an older build. The release workflow builds for several platforms, including two Linux targets, and the Linux builds must run across distributions.

## Decision

`version::is_newer` compares only the dotted numeric core and ignores everything from the first `-` or `+`. Two versions with the same core never trigger an update, whichever suffixes they carry. That rule cannot start an update loop and cannot install an older build.

`Cargo.toml` sets `lto = true`, `codegen-units = 1`, `strip = true`, and `panic = "abort"` in the release profile, because the binary runs at the start of every Claude session.

Both Linux targets are `*-unknown-linux-musl` and link statically, so one binary runs on any distribution of that architecture and has no glibc version floor. `ring` compiles C, so the workflow names `musl-gcc` explicitly for both targets rather than relying on the `cc-rs` guess.

## Consequences

`0.2.0-rc1` and `0.2.0` are indistinguishable to the client. A release build is slower to produce, and a panic gives no unwind or backtrace. Static Linux binaries avoid a glibc version floor, and the explicit `musl-gcc` name keeps the build from depending on a `cc-rs` guess.
