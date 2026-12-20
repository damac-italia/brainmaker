# brainmaker

`brainmaker` is a single Rust binary that keeps `~/.brainmaker/content` in step
with a content API, replaces itself with signed releases, links synced skills
and session context into `~/.claude`, uploads outbox notes and structured
diagnostics, and provides fleet administration commands under `admin`. A second
binary, `brainmaker-sign` (`--features sign`), generates Ed25519 keys and signs
manifests and content releases.

## Requirements

Building and checking from source requires the Rust toolchain pinned in
[rust-toolchain.toml](rust-toolchain.toml) (`rustc`, `cargo`, `rustfmt`,
`clippy`), POSIX `/bin/sh`, `shellcheck`, `shfmt`, and the `arch` checker
(resolved automatically by `tools/arch`).

## First steps

Place the `brainmaker.env` provisioning file supplied by your administrator
beside the `brainmaker` binary and run:

```sh
./brainmaker
./brainmaker link
```

The first run validates and seals the endpoints and credentials into
`~/.brainmaker/confidential/config.enc`, deletes the plain provisioning file,
and downloads the signed content archive. `link` wires the synced skills and
`SessionStart` hook into `~/.claude` (and installs an hourly LaunchAgent on
macOS).

## Common commands

Run repository checks and tests through `tools/`:

```sh
tools/check             # Run the full verification gate
tools/check-docs        # Validate docs, frontmatter, links, and secrets
tools/test [filter]     # Run unit and integration tests (with --features sign)
tools/fmt [--check]     # Format Rust and shell sources, or verify without edits
```

## Documentation

Start at [docs/INDEX.md](docs/INDEX.md) for the complete documentation map,
[docs/guide.md](docs/guide.md) for operator and administrator workflows,
[docs/man/brainmaker.md](docs/man/brainmaker.md) for full command and option
reference, [docs/man/brainmaker.env.md](docs/man/brainmaker.env.md) for the
provisioning file format, [docs/server-api.md](docs/server-api.md) for the HTTP
contract, [docs/security.md](docs/security.md) for the trust model, and
[docs/releasing.md](docs/releasing.md) for signing keys and release steps.
Contributor and agent rules live in [AGENTS.md](AGENTS.md).

## License

Licensed under the GNU General Public License v3.0 or later
(`GPL-3.0-or-later`). See [LICENSE](LICENSE).
