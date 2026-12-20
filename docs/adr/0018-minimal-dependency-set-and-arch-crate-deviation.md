+++
title = "ADR-0018: Minimal dependency set and arch crate deviation"
kind = "adr"
status = "accepted"
date = 2026-12-20
aliases = ["adr-0018", "dependency-set", "rust-crates", "arch-deviation"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../releasing.md"]
+++

# ADR-0018: Minimal dependency set and arch crate deviation

## Context

`brainmaker` is a single-binary synchronous CLI that runs at the start of every Claude session. The crate keeps its dependency set small. The `arch` blessed pilot stack recommends `reqwest` with `tokio` for HTTP, separate crates such as `sha2` and `hmac` for cryptography, and `thiserror` for error types. The project records a `rust-crates` deviation for three crates in `Cargo.toml`: `ureq`, `ring`, and `zip`.

## Decision

The dependency set stays small. `ring` computes SHA-256 as well as the AEAD, HKDF, and Ed25519 operations, so no separate hash crate is needed. The home directory comes from `std::env::home_dir`. `zip` builds with the `deflate-flate2-zlib-rs` feature alone, which reads deflate and does not build the zopfli compressor. `ureq` stays below 3.6, because its own TLS feature then builds `aws-lc-rs`, a second crypto library beside `ring`. HTTP Basic needs one base64 encoding, which `auth::base64` carries in about 20 lines. Every dependency uses an exact `=` pin and `default-features = false`, with only the used features named: `anyhow =1.0.105` with `["std"]`, `ring =0.17.14` with `["alloc", "dev_urandom_fallback"]`, `serde =1.0.230` with `["derive", "std"]`, `serde_json =1.0.157` with `["preserve_order", "std"]`, `ureq =3.5.2` with `["gzip", "rustls"]`, and `zip =9.10.0` with `["deflate-flate2-zlib-rs"]`.

The project records the deviation in `arch.toml` under `[[deviations]]` with `rule = "rust-crates"` and `adr = "ADR-0018"` for the three non-blessed crates:

`ureq =3.5.2` with `["gzip", "rustls"]` replaces `reqwest` and `tokio`. The binary is a synchronous single-shot CLI with no async runtime needed. `ureq` stays at `=3.5.2` for now because `ureq` 3.6 selects `aws-lc-rs` under its `rustls` feature, and keeping `ring` requires adding `rustls` as a direct dependency with its `ring` feature and supplying its provider explicitly.

`ring =0.17.14` with `["alloc", "dev_urandom_fallback"]` replaces separate `sha2`, `hmac`, and other crates. It covers AES-256-GCM, HKDF-SHA256, SHA-256, Ed25519, and TLS in one crypto library, and avoids system OpenSSL and macOS LibreSSL.

`zip =9.10.0` with `["deflate-flate2-zlib-rs"]` provides pure-Rust deflate decompression for content archives without zopfli.

`anyhow =1.0.105` is present on this branch as of 2026-12-20 while the typed error migration proceeds separately.

## Consequences

A few small functions live in this crate rather than in a dependency, and their tests live here too. The crate avoids a separate hash crate, the `dirs` crate, the zopfli compressor, and a second crypto library beside `ring`. Keeping `ureq` at `=3.5.2` holds the TLS stack on `ring` until `rustls` is added as a direct dependency with its `ring` feature and its provider supplied explicitly.

Exact pins make every dependency bump deliberate, and the `rust-crates` deviation records the three deviating crates against the `arch` pilot stack. `anyhow` remains present while the typed error migration is in progress.

## Alternatives

The blessed `reqwest` and `tokio` stack was rejected because the synchronous single-shot CLI needs no async runtime. Separate `sha2`, `hmac`, and other crates were rejected because `ring` covers AES-256-GCM, HKDF-SHA256, SHA-256, Ed25519, and TLS in one library and avoids system OpenSSL and macOS LibreSSL. The `dirs` crate was rejected in favor of `std::env::home_dir`, and the zopfli compressor was rejected because nothing here calls it. `ureq` 3.6 was rejected because it selects `aws-lc-rs` under its `rustls` feature, a second crypto library beside `ring`.
