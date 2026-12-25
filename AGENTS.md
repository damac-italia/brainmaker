# Working on brainmaker

`brainmaker` is a single Rust binary that keeps `~/.brainmaker/content` in step
with a content API, replaces itself with signed releases, links content into
`~/.claude`, uploads outbox notes and structured diagnostics, and carries the
`admin` subcommands. A second binary, `brainmaker-sign`
(`src/bin/brainmaker-sign.rs`), builds only with `--features sign` and never
ships to clients.

## Reading order

1. Global VM rules (`/etc/orc/AGENTS.md`) and the task brief.
2. [docs/INDEX.md](docs/INDEX.md) to find the document that owns the subject.
3. [docs/security.md](docs/security.md) before changing auth, crypto, archive
   extraction, outbox upload, diagnostics, or removal logic.
4. [docs/architecture.md](docs/architecture.md) and
   [docs/adr/INDEX.md](docs/adr/INDEX.md) before changing module boundaries,
   dependencies, or core invariants.
5. `arch-writing` skill before editing any human-facing documentation, manual
   page, ADR, or error message.

## Fact ownership

| Subject | Authoritative file |
|---|---|
| Overview, toolchain, common commands, license | [README.md](README.md) |
| Documentation catalog | [docs/INDEX.md](docs/INDEX.md) |
| Operator and administrator usage guide | [docs/guide.md](docs/guide.md) |
| Signing keys, Forgejo/GitHub workflows, release steps, local builds | [docs/releasing.md](docs/releasing.md) |
| `brainmaker` CLI commands, options, outputs, env vars, exit codes | [docs/man/brainmaker.md](docs/man/brainmaker.md) |
| `brainmaker-sign` CLI usage and payload checks | [docs/man/brainmaker-sign.md](docs/man/brainmaker-sign.md) |
| Provisioning file format, discovery, and route keys | [docs/man/brainmaker.env.md](docs/man/brainmaker.env.md) |
| HTTP routes, diagnostic report schema, removal order schema | [docs/server-api.md](docs/server-api.md) |
| Components, module graph, boundaries, on-disk data model | [docs/architecture.md](docs/architecture.md) |
| Runtime execution paths and sequence diagrams | [docs/flow.md](docs/flow.md) |
| Trust model, trust boundaries, size caps, dependency policy | [docs/security.md](docs/security.md) |
| Architectural decisions (`ADR-0001` through `ADR-0021`) | [docs/adr/INDEX.md](docs/adr/INDEX.md) |
| Design proposals; each one says which of its parts are built | [docs/design/scheduled-agent.md](docs/design/scheduled-agent.md), [docs/design/status-and-agent-health.md](docs/design/status-and-agent-health.md) |
| Release history and release notes source | [CHANGELOG.md](CHANGELOG.md) |
| Standard version, metadata, and declared deviations | [arch.toml](arch.toml) and [arch.lock](arch.lock) |
| Pinned Rust toolchain | [rust-toolchain.toml](rust-toolchain.toml) |
| Authoritative verification gate | [tools/check](tools/check) |

## Files that you must never open, print, or commit

- `signing.key`, `content-signing.key`, and `removal-signing.key` in the
  repository root are private signing keys. So is `removal-signing.key` under
  an installation root, which `admin retire` signs with.
- `brainmaker.env`, `.brainmaker.env`, and any `*.env` file hold a client
  secret.

`.gitignore` excludes all of these files and `dist/`.

## Hard invariants and safety rules

- **Everything on `master` becomes public on GitHub at the next release.**
  Never put an internal host, a customer endpoint, or any personal data into
  any repository file or commit message. Use `api.example.test` as the only
  example host and say "the maintainer", never a person's name.
- **No URL with a host** may enter the configuration module (`src/config.rs` and
  the files below `src/config/`), the authentication module (`auth`), or the CLI
  help text (`cli`). Unit tests fail when one does.
- **Never print, log, or format a client identifier, client secret, or access
  token** into text a person or log can read. The admin commands are the one
  exception: they print client IDs reported by the server so the administrator
  can distinguish machines, and a client ID alone authenticates nothing. No
  command ever prints the credential of the machine it runs on.
- **The diagnostic report and run log hold fixed words, bounded numbers,
  content hashes, and versions, and nothing else.** Never add a free-text field
  (no error message, path, URL, note name, or note text). Failures enter the
  run log as a `Cause` (`cause`) and refused notes as a `Rule` (`outbox::note`).
  Any new word requires matching support on the server, which rejects unknown
  words.
- **The server never tells the client what to send or run.** Nothing a command
  does may depend on the response body of a diagnostic report or removal report.
- **The removal order is the one thing a client obeys on another party's
  word**, and that word is a key in `REMOVAL_KEYS`, never the server. `sync`
  obeys only when `removal` verifies the signature against `REMOVAL_KEYS` and
  matches this client's ID. An order runs `uninstall` and can do nothing else.
  Never add a second order, a field widening what an order removes, or a path
  that skips signature verification without the maintainer's word. See
  [docs/security.md](docs/security.md#the-removal-order) and
  [ADR-0017](docs/adr/0017-signed-removal-order.md).
- **`removal::Signer` is the single place** that reads a private key from
  outside the sealed store (for `admin retire`). Never print, log, send, or
  write that key, and sign nothing with it except removal orders and the
  startup probe that checks the key against `REMOVAL_KEYS`.
- **Validate every network value** before it enters a URL, path, or header.
- **Key lists stay one key per line and disjoint.** `PUBLIC_KEYS`,
  `CONTENT_KEYS`, and `REMOVAL_KEYS` in `src/signature.rs` keep one 64-hex key
  per line; no key may appear in two lists. `.github/workflows/release.yml`
  parses the first two blocks with `sed` and `grep`. `REMOVAL_KEYS` may be
  empty, in which case the binary obeys no removal orders.
- **No panics on network data.** The release profile sets `panic = "abort"`, so
  code handling network input must not panic.
- **Only `src/commands/output.rs` writes to standard output and standard error.**
  `src/main.rs` and the files below `src/commands/` call it, and no other module
  of `brainmaker` prints: each one returns a typed error or reports through the
  `log` closure it receives. Do not use `println!`, `print!`, `eprintln!`, or
  `eprint!` in the program, because they panic when the write fails.
- **No `#[allow(...)]` attributes.** Do not suppress compiler or clippy lints.
- **Do not hand-edit managed files.** `arch sync` generates `arch.lock`,
  `.editorconfig`, `.shellcheckrc`, `clippy.toml`, and `rustfmt.toml`.
- **Exact dependency pins and review.** Every requirement in `Cargo.toml` is an
  exact `=` pin with `default-features = false`. Any new dependency needs a
  review (see [docs/security.md](docs/security.md#dependency-policy) and
  [ADR-0018](docs/adr/0018-minimal-dependency-set-and-arch-crate-deviation.md)),
  and `Cargo.lock` must be committed with the change.

## Checks, builds, and traps

- **One gate:** run `tools/check` (or `orc-build check` in an orc task). It
  runs the toolchain pin check, `sh -n` and `shellcheck` on `tools/*`,
  `tools/fmt --check`, `cargo build --locked --workspace --all-targets --features sign`
  through `clippy-driver` with warnings denied, `arch check`, and `tools/test`.
  Plain `cargo test` skips `src/bin/brainmaker-sign.rs`; `tools/check` includes it.
- **One build for Clippy and the tests.** `tools/check` sets
  `RUSTC_WORKSPACE_WRAPPER` and `CLIPPY_ARGS` for the build and for `tools/test`,
  so the tests run what Clippy compiled. Both commands need the same features and
  the same `CARGO_INCREMENTAL`, or the crate compiles twice. Never export the two
  variables: a release build must not go through `clippy-driver`. This is safe only
  while `Cargo.toml` sets `unsafe_code = "forbid"`, because `clippy-driver` turns
  off debug checks for null and misaligned pointers. A plain `tools/test` compiles
  this crate once more, and no dependency.
- **Keep `target/` inside the checkout.** Every build goes into `target/` of
  the checkout, which can live on a shared RAM tmpfs. Never set
  `CARGO_TARGET_DIR` in a script, `.cargo/config.toml`, or doc. The sole
  exception is the compiled `arch` binary cached by `tools/arch`.
- **Platforms:** releases target Linux, macOS, and Windows. Code gated by
  `#[cfg(target_os = ...)]` or `#[cfg(windows)]` does not compile on Linux, so
  local Linux checks do not verify it. `.github/workflows/release.yml`'s `test`
  job is the only place macOS and Windows compile and test, and a failure there
  stops a release rather than a Forgejo merge. Always construct test paths with
  `Path::join`, never hardcoded `/` separators.

## Testing rules

- Put unit tests in `#[cfg(test)] mod tests` inside the module they cover.
  Integration tests for scripts or binary contracts belong in `tests/` (such as
  `tests/release_notes.rs`, `tests/man_page.rs`, and `tests/command_line.rs`,
  which compares exit codes and output with `tests/command_line.txt`).
- Write test names as `snake_case` sentences.
- Tests must use loopback addresses only, never the real home directory, and
  unique temporary directories under `std::env::temp_dir()`.
- Use `testutil` helpers (loopback HTTP server, test signer, zip builder) for
  tests that need a server. Construct token routes with `Route::token` so each
  test declares the expected scope. Remember the mock server returns `404` for
  unregistered routes; tests for new endpoints must still pass against an older
  server lacking that route.
- `diagnostics` and `removal` read or clean `~/.claude`; in tests they touch no
  directory outside the root unless registered with
  `diagnostics::look_in_this_test`.
- Unit tests see no provisioning file and no environment variable of the
  machine: `provision::Surroundings` defaults to empty and `env_value` returns
  `None` under `#[cfg(test)]`. Pass explicit `provision::Surroundings` to
  `find_in` in unit tests, and cover the real environment in
  `tests/command_line.rs`.
- Trust test keys with `Signer::trust` for software manifests and content
  releases, and `Signer::trust_for_removal` for removal orders.

## Update checklist

- Update the authoritative document in the Fact ownership table whenever
  behavior, options, routes, limits, or structure changes, and bump
  `verified = YYYY-MM-DD` on every modified file under `docs/`.
- Keep `docs/man/brainmaker.md` in sync with `brainmaker --help` and
  `brainmaker admin --help` (`tests/man_page.rs` enforces coverage).
- Record durable architectural choices as a new sequential ADR under
  `docs/adr/` and register it in [docs/adr/INDEX.md](docs/adr/INDEX.md).
  Declare any new `arch` deviation in `arch.toml` pointing to an accepted ADR.
- Run `tools/check-docs` for documentation-only changes, and `tools/check`
  before committing code changes.

## Commits and releases

- Commit every change through `ship` (`ship plan`, then `ship commit --stdin`).
  Use an imperative conventional-commit subject (`type(scope): summary`, at
  most 72 characters, lowercase after `: `, no trailing period) followed on
  line 2 with no blank line by `- ` bullets stating what changed and why.
- Releases bump `Cargo.toml` and `Cargo.lock` and add a version section to
  `CHANGELOG.md` through a Forgejo pull request. The maintainer then tags
  `v<version>` and pushes `master` and the tag to GitHub
  (`git push github master v<version>`). See
  [docs/releasing.md](docs/releasing.md). Never push a tag without instruction.
