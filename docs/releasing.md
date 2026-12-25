+++
title = "Building and releasing"
kind = "guide"
aliases = ["releasing", "release", "build", "signing", "keys", "contributing", "ci"]
verified = 2026-12-25
related = ["INDEX.md", "guide.md", "man/brainmaker-sign.md", "server-api.md", "security.md", "adr/0019-forgejo-development-and-github-only-releases.md"]
+++

# Building and releasing

`brainmaker` builds on macOS, Linux, and Windows. Development and its checks
happen on Forgejo. GitHub runs the release workflow and a second workflow
that retries jobs when no runner was available.

## Build and test locally

The compiler is pinned to 1.100.1 in `rust-toolchain.toml`; `rust-version` is
1.100. Every requirement in `Cargo.toml` is an exact `=` pin with the default
features off. The lint tables in `Cargo.toml` are `clippy::all` and
`clippy::pedantic`. `arch.toml` and `arch.lock` name the version of the
engineering standard `arch`, and `arch sync` writes `.editorconfig`,
`.shellcheckrc`, `clippy.toml`, and `rustfmt.toml`. Do not edit those four
files by hand.

```bash
tools/check
```

`tools/check` is the one gate. It checks the toolchain pin, the shell scripts
with `sh -n` and `shellcheck`, the format with `tools/fmt --check`, clippy
with `--features sign` and warnings denied, the `arch` check, and the tests
through `tools/test`. Clippy and the tests share one build, in which
`clippy-driver` compiles this crate; release builds use plain `rustc`. It needs
`cargo` with Rust 1.100.1, `shellcheck`, `shfmt`, and the `arch` program, from
`ARCH_BIN`, from `PATH`, or built from a checkout in `/opt/arch` or `../arch`.

`tools/test [filter]` runs all tests with `--features sign`, or only those
whose name contains the filter. `tools/fmt [--check]` formats the Rust code and
the shell scripts, or checks them. `tools/check-docs` runs `arch check-docs`
alone. `--features sign` covers `src/bin/brainmaker-sign.rs`, which a plain
`cargo build` skips.

The unit tests are in `#[cfg(test)]` modules beside the code that they cover.
An integration test for a script is in `tests/`, as `tests/release_notes.rs`
is. `AGENTS.md` holds the rules of the repository. The POSIX sh entry points
in `tools/` are `check`, `test`, `fmt`, `check-docs`, `make-manifest`,
`check-store`, `release-notes`, `retry-release`, and `arch`.

Build a release binary with:

```bash
cargo build --release --locked
```

`BRAINMAKER_CONFIG_KEY` seals each employee's stored settings. It is read at
build time, and `build.rs` declares the rebuild dependency. A local
`cargo build` uses the development key, so a locally built binary cannot open a
store written by a release build, and the reverse also holds. That is the key
binding working. Reimport the provisioning file after you switch binaries.

Every build goes into `target/` of the checkout. Keep `target/` there because
it can be on a RAM tmpfs, and never set `CARGO_TARGET_DIR` or another target
folder in a script, in `.cargo/config.toml`, or in a document. The one
exception is the compiled `arch` program, which `tools/arch` keeps in the
user's cache folder. The development profile keeps only line tables for this
crate and no debug data for its dependencies, so `target/` stays small and a
backtrace still names the file and line of this crate's own code.

macOS builds both of its own targets with no extra tooling:

```bash
rustup target add x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin
```

The Linux and Windows targets need a C cross-compiler, because `ring` compiles
C. `rustup target add` alone is not enough. Use the workflow, or install
`cargo-zigbuild` or `cross`.

### Release targets

`.github/workflows/release.yml` builds five platforms. Each target builds on its
own native runner, so nothing is cross-compiled. The two Linux targets link
against musl, so there is no glibc version floor.

| Platform key | Runner | Rust target | Linking |
|---|---|---|---|
| `darwin-arm64` | `macos-15` | `aarch64-apple-darwin` | dynamic, system libraries |
| `darwin-x86_64` | `macos-15-intel` | `x86_64-apple-darwin` | dynamic, system libraries |
| `linux-x86_64` | `ubuntu-22.04` | `x86_64-unknown-linux-musl` | static |
| `linux-arm64` | `ubuntu-22.04-arm` | `aarch64-unknown-linux-musl` | static |
| `windows-x86_64` | `windows-2022` | `x86_64-pc-windows-msvc` | dynamic, system libraries |

Every job uses the toolchain that `rust-toolchain.toml` pins, so a release is
built by the compiler that tested it. The workflow signs each macOS build with
an ad-hoc signature (`codesign -s -`). Without it, a binary that arrives over
the network does not start on Apple Silicon. Every build job then runs its own
binary with `--version` and compares the output against `Cargo.toml`.

### Build a local manifest

Name each binary `brainmaker-<version>-<platform-key>[.exe]`, put them in one
directory, and write the manifest:

```bash
tools/make-manifest dist 0.1.10
```

The command computes each SHA-256 and writes `dist/manifest.json`. It takes no
URL, and the manifest holds none: each client derives the download address from
the base URL and `BRAINMAKER_SOFTWARE_BINARY_PATH` in its own provisioning
file.

That manifest is unsigned, and `brainmaker` refuses an unsigned manifest. Sign
it, then check the result against the keys this revision compiles in:

```bash
cargo run --features sign --bin brainmaker-sign -- sign signing.key dist/manifest.json dist/manifest.signed.json
```

```bash
cargo run --features sign --bin brainmaker-sign -- verify dist/manifest.signed.json $(sed -n '/^pub const PUBLIC_KEYS/,/^];/p' src/signature.rs | grep -Eo '"[0-9a-fA-F]{64}"' | tr -d '"')
```

The command reads the `PUBLIC_KEYS` block alone, as the release workflow does.
A grep over the whole file would also pass the `CONTENT_KEYS` key, and
`verify` passes when any key given accepts.

## Signing keys

`brainmaker` installs only a software manifest signed with an Ed25519 key it
trusts. Content carries a signature too, and a removal order carries a third.
Each capability verifies against its own list in `src/signature.rs`:
`PUBLIC_KEYS` for software, `CONTENT_KEYS` for content, and `REMOVAL_KEYS` for
removal orders. A unit test fails the build if a key appears in two lists.

`brainmaker-sign` is the signing tool. It is not part of the shipped binary,
and a plain `cargo build` skips it. `brainmaker-sign verify` checks software
manifests and content releases, identifies which payload shape it read, and
refuses any other payload (including removal orders). The release also publishes
`brainmaker-sign-<version>-linux-x86_64`, so a deploy host can sign without a
Rust toolchain.

### The software key

Set this up once, before the first release:

```bash
cargo run --features sign --bin brainmaker-sign -- keygen signing.key
```

The tool writes a new PKCS#8 Ed25519 private key with mode `0600` from the
moment it is created on Unix, and prints the public key. It fails when anything
exists at the path, a symbolic link included. Then:

1. Paste the printed line into `PUBLIC_KEYS` in `src/signature.rs`, and
   commit it. The public key is public, so it belongs in the repository.
2. Store the contents of `signing.key` in the repository secret
   `BRAINMAKER_SIGNING_KEY`.
3. Keep `signing.key` off every machine that serves the API, and out of git.

An installed client checks a manifest with the keys in its own build, and a
manifest verifies when any of those keys accepts it. To rotate the key, keep
this order:

1. Generate the new pair. Put the new public key first in `PUBLIC_KEYS`, and
   keep the old one.
2. Release that version, and leave the secret `BRAINMAKER_SIGNING_KEY` as it
   is. This release must be signed with the old key, because the installed
   clients hold only the old one.
3. Wait until every client runs that version. `brainmaker admin status --json`
   lists each client with its `brainmaker_version`. Without `--json`, the line
   of an operator shows only the client that the server saw last.
4. Change `BRAINMAKER_SIGNING_KEY` to the new key. Every later release is signed
   with it.
5. Remove the old public key in a later release.

The workflow cannot catch a wrong order, because it checks the manifest with the
keys of the new revision. A first release signed with the new key passes that
check, and every installed client refuses it.

### The content key

Content verifies against `CONTENT_KEYS` rather than `PUBLIC_KEYS`. Generate it
the same way, and put the public half in that second list:

```bash
cargo run --features sign --bin brainmaker-sign -- keygen content-signing.key
```

The two lists exist so that one capability is not the other. The software key
signs what replaces the running executable, and it stays off every server. The
content key signs what lands in `content/`, so whoever publishes content holds
it: a deploy host, in practice. With one shared list, that host could sign a
software manifest and replace every binary in the fleet.

Sign an archive after it is built, and publish the envelope with it:

```bash
cargo run --features sign --bin brainmaker-sign -- \
  sign-content content-signing.key content.zip <hash> latest.json
```

`sign-content` writes the time of signing as the sequence. An optional fifth
argument names another whole number. Every client refuses a release whose
sequence is not higher than the one it holds.

To rotate the key, keep the same order as for the software key: add the new
public key to `CONTENT_KEYS` and keep the old one, release, and wait until every
client runs that release. Only then sign content with the new key. A client whose
build does not hold the new key refuses that content.

### The removal key

A removal order verifies against `REMOVAL_KEYS`, a third list. Generate the
pair the same way, and put the public half in that list:

```bash
cargo run --features sign --bin brainmaker-sign -- keygen removal-signing.key
```

Then move `removal-signing.key` to `~/.brainmaker/removal-signing.key` on the
machine of the admin who takes people off the team. `brainmaker admin retire`
signs with it there. No command writes that file, and `uninstall` leaves it.
Keep it off every other machine, and out of git.

A build with an empty list obeys no removal order, and `brainmaker status` then
reports `0 trusted removal key(s)`. That is a usable build: leave the list
empty when you want no removal from a distance. The release workflow does not
ask for this key.

The key gets a list of its own because it is a capability of its own. It can
make one client run `uninstall`, and it can install nothing. Whoever holds the
content key cannot remove a client, and whoever holds the removal key cannot
publish content or software.

A client obeys an order only from a key in its own build. So add the key,
release, and wait until the fleet runs that release, before the first order. To
rotate the key, put the new public key first in the list and keep the old one,
as for the other two lists. Rotate it when the admin who holds it leaves: the
file stays on that person's machine.

## Development and CI

Development happens on Forgejo. `.forgejo/workflows/ci.yml` runs `tools/check`
on Linux, only when a person starts it, and it holds no secret. It has
`workflow_dispatch` only. Never add repository secrets there: untrusted
branches can edit that file.

GitHub builds releases and does nothing else. `.github/workflows/release.yml`
starts on a tag `v*`, or by hand as a rehearsal that publishes nothing. Its
jobs run in this order:

1. `preflight`: on a tag, the tag must name the version in `Cargo.toml`, and
   `CHANGELOG.md` must hold a section for it. Else the release stops.
2. `test`: clippy and the tests, both with `--features sign`, on Linux arm64
   (`ubuntu-24.04-arm`), macOS arm64 (`macos-15`), and Windows
   (`windows-2022`). It holds no secret. This is the only place that compiles
   and tests the code for macOS and Windows.
3. `build`: the five platform binaries, only after `preflight` and `test`
   passed. The `linux-x86_64` build must also open a configuration store that
   the last published program sealed, which proves that the configuration key is
   still the same.
4. `manifest`: the manifest, which must hold exactly the five platforms, its
   signature, the check of the signature, and the GitHub release, whose notes
   are the section from `CHANGELOG.md`. Directly before the release, the tag
   must still name the commit that the run built.

Runs for the same ref wait for each other. GitHub keeps one waiting run per ref,
and a newer one replaces it. When a tag moves, the run for the new
commit starts after the old run has ended, and the old run publishes nothing
once it finds that the tag names another commit. Delete the tag on GitHub to
stop a release that has not reached its last step: the run then fails, and
`gh release create --verify-tag` never makes the tag again.

Every job uses the toolchain of `rust-toolchain.toml`. The `test` job keeps
`BRAINMAKER_CONFIG_KEY` unset on purpose: the tests seal and open their own
values with the development key. The `build` job sets `BRAINMAKER_CONFIG_KEY`
from the secret, because a build without the key would ship the published
development key, and every employee's sealed configuration would be readable
with a stock build. It fails when that secret is not set, when `PUBLIC_KEYS`
in `src/signature.rs` is empty, because such a binary could never install an
update, and when `CONTENT_KEYS` is empty, because such a binary could never
install content. The `manifest` job builds the signing tool with no secret in
the environment, then passes the signing key through `BRAINMAKER_SIGNING_KEY`
without writing it to the runner's disk. On a `v*` tag it verifies the signed
manifest against `PUBLIC_KEYS` alone, so a manifest signed with the content key
cannot pass that check.

`workflow_dispatch` runs the same jobs as a rehearsal. Such a run signs and
publishes nothing, whatever ref it starts from. Only the push of a `v*` tag
starts a run that checks that the signing key is set, signs the manifest,
verifies it, and creates the release.

The repository secrets the workflow needs are:

| Kind | Name | Purpose |
|---|---|---|
| Secret | `BRAINMAKER_CONFIG_KEY` | Seals each employee's stored settings. The workflow fails without it. |
| Secret | `BRAINMAKER_SIGNING_KEY` | Signs the software manifest. A run for a `v*` tag fails without it. A run started by hand does not read it. |

The workflow also reads one repository variable, which is not a secret:

| Kind | Name | Purpose |
|---|---|---|
| Variable | `BRAINMAKER_CONFIG_KEY_CHANGED_IN` | Holds one version, such as `0.2.0`. The build of that version alone skips the check against the last release, so it accepts another `BRAINMAKER_CONFIG_KEY`. |

Set the variable only when you change the key on purpose. A changed key makes
every installed machine import a new provisioning file. The new program cannot
open the store that the old one sealed, so every command that loads settings
fails, `self-update` included, and the first import deleted the old file. The
variable can stay after that release, because the next version differs. To test
a new secret before you push a tag, start the workflow by hand: the rehearsal
makes the same check.

There is no Dependabot configuration and no advisory workflow. The maintainer
checks advisories before a release.

The workflow takes no URL as input, and it publishes none. The manifest carries
a version and one SHA-256 per platform. Each client derives the download
address from the base URL and the routes in its own provisioning file, so the
workflow logs, the release notes, and the release assets disclose nothing about
where the API is served.

## Release steps

Everything on `master` becomes public on GitHub at the next release.

1. Check the crates in `Cargo.lock` and the actions in the workflow files
   against the RustSec advisory database and the GitHub advisory database.
   Update any affected crate or action through a pull request on Forgejo before
   starting the release.
2. On Forgejo, raise `version` in `Cargo.toml` and `Cargo.lock`, and change
   `## Unreleased` in `CHANGELOG.md` to `## <version> (<date>)` with the
   notes of that release. Merge the change through a pull request.
3. The maintainer tags that commit and pushes `master` and the tag to GitHub.
   In the maintainer's clone, `origin` is the Forgejo forge and `github` is the
   public repository: `git tag v0.1.10 && git push github master v0.1.10`.
   Nothing else is ever pushed there. The `preflight` job stops the release
   when the tag does not name the version in `Cargo.toml`, or when
   `CHANGELOG.md` holds no section for that version.
4. Download the release assets.
5. Upload the five binaries to the software binary route, named exactly as the
   release names them. The client asks for `BRAINMAKER_SOFTWARE_BINARY_PATH`
   with `{version}`, `{platform}`, and `{ext}` filled in, so the served name
   must match that route.
6. Upload `manifest.signed.json` to the software manifest route last. A
   manifest whose version has no binary uploaded yet makes every `self-update`
   fail.

Serve `manifest.signed.json` byte for byte. The signature covers the exact
bytes, so a proxy that reformats the JSON breaks every client.
`manifest.json` is the unsigned copy attached to the GitHub release for
inspection; do not upload or serve it on the API host.

The `manifest` job creates the GitHub release, whose notes are the section of
that version from `CHANGELOG.md`. The notes are public, so keep endpoints out
of that file.

## Release helper scripts

### tools/make-manifest

Writes the unsigned software manifest for a directory of built binaries.

```bash
tools/make-manifest <dist-dir> <version> [<platform-key>...]
```

| Argument | Required |
|---|---|
| `<dist-dir>` | yes |
| `<version>` | yes |
| `<platform-key>...` | no |

The command takes no URL, and the manifest it writes holds none. It reads every
file named `brainmaker-<version>-<platform-key>[.exe]` in `<dist-dir>`,
computes each SHA-256, and writes `<dist-dir>/manifest.json`. It prints a
checksum line for each platform to standard error.

With platform keys, the directory must hold exactly those platforms. The
command names each missing and each unexpected platform on standard error,
writes no manifest, and exits 1. The release workflow passes its five keys, so
a new platform in the build matrix needs its key there too. Without keys, any
set of at least one platform gives a manifest.

It exits 2 with fewer than two arguments, and exits 1 when the directory is
absent, when the version fails the `[A-Za-z0-9.+-]{1,64}` check, when no
matching file is present, when the platform key cannot be read from a matching
name, or when two files give the same platform, one with `.exe` and one
without. It also fails when neither `sha256sum` nor `shasum` is available.

Its output is unsigned, and `brainmaker` refuses an unsigned manifest. Sign it
with `brainmaker-sign`; [Build a local manifest](#build-a-local-manifest)
shows the commands.

### tools/check-store

Checks that a new program opens a configuration store that an old one sealed.
The release workflow runs it with the last published program and the new one.

```bash
tools/check-store <old-program> <new-program>
```

| Argument | Required |
|---|---|
| `<old-program>` | yes |
| `<new-program>` | yes |

The old program imports a provisioning file into a temporary root, and the new
program must then report `read from the sealed store` for the same root. Two
builds with different values of `BRAINMAKER_CONFIG_KEY` fail this check, and so
do two builds with different formats of the store. Both programs must run on
the same machine, because the store is bound to it.

The command runs copies of the two programs in a temporary directory, with an
empty home directory and none of the caller's environment except `PATH`, so it
reads and changes no settings of the machine. The provisioning file names a
closed loopback port and holds no secret.

It exits 2 on a wrong argument count. It exits 1 when a program cannot be
copied, when the old program cannot import the file, and when the new program
cannot open the store.

### tools/release-notes

Prints the section of a version from `CHANGELOG.md`, without its heading. The
release workflow uses the text as the notes of the GitHub release.

```bash
tools/release-notes <version>
```

| Argument | Required |
|---|---|
| `<version>` | yes |

The section starts at the heading `## <version>` or
`## <version> (<date>)` and stops before the next line that starts with
`## `. Empty lines at the start and the end of the section are dropped.
`CHANGELOG_PATH` names another changelog file instead of the `CHANGELOG.md` in
the repository root; the test uses this.

It exits 2 on a wrong argument count. It exits 1 when the version fails the
`[A-Za-z0-9.+-]{1,64}` check, when the version is `Unreleased`, which is not a
release version, when `CHANGELOG.md` is absent, and when the file holds no
section for the version, an empty one, or two of them. It also exits 1 when
`awk` is missing.

### tools/retry-release

```sh
tools/retry-release <owner/repo> <run-id>
```

Use the numeric ID from the release run URL. The script needs `gh`
authenticated with permission to rerun jobs. It exits 0 if the run succeeded
and 1 otherwise, including when the API request fails.

On a failed run, the script checks the newest attempt. At least one cancelled
job must have an empty runner name and no steps. A failed or timed-out job
blocks the retry, as does cancellation of the run itself. Both release matrices
disable fail-fast so that other jobs can finish.

`.github/workflows/retry-release.yml` runs this command on Linux after a
failed first attempt, including a rehearsal. It checks out the default branch
and uses only the job token. The script asks GitHub to rerun failed jobs up
to five times. It waits for each new attempt to finish rather than relying
on another workflow event. The retry workflow stops after 165 minutes.

## Cross-building linux-arm64 without an arm64 runner

GitHub's arm64 Linux runners are free for public repositories and need a paid
plan for private ones. Two jobs use them: `test` runs on `ubuntu-24.04-arm`, and
the `linux-arm64` build runs on `ubuntu-22.04-arm`. If they cannot start, change
both. In the matrix of `test`, replace `ubuntu-24.04-arm` with another Linux
runner, such as `ubuntu-24.04`, because `build` waits for `test`.

Then cross-compile the build on the x86_64 runner: set the `linux-arm64` matrix
runner to `ubuntu-22.04`, install `gcc-aarch64-linux-gnu`, target
`aarch64-unknown-linux-gnu`, and set both `CC_aarch64_unknown_linux_gnu` and
`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER` to `aarch64-linux-gnu-gcc`. Then
skip the `--version` check for that target, because an arm64 binary does not run
on an x86_64 runner. That build links against glibc, so it will not run on an
older distribution.

## Contributing and license

The release builds macOS, Linux, and Windows. Code under
`#[cfg(target_os = ...)]` or `#[cfg(windows)]` does not compile on the other
systems, so a local run does not check it. The `test` job of
`.github/workflows/release.yml` runs on Linux, macOS, and Windows. It is the
only place that compiles and tests the code for macOS and Windows, and a failed
test there stops a release, not a merge. A path in a test must suit each
system: build it with `Path::join`, and do not write `/` as a separator.

`brainmaker` is free software under the GNU General Public License, version 3
or later (GPL-3.0-or-later): you can redistribute it and modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. `LICENSE` holds the full text. The program is distributed in the hope
that it will be useful, but WITHOUT ANY WARRANTY; without even the implied
warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
General Public License for more details.

`Cargo.lock` names 77 crates besides `brainmaker` itself. Every one of them
carries a permissive license that GPL-3 accepts: MIT, Apache-2.0,
`Apache-2.0 WITH LLVM-exception`, ISC, BSD-3-Clause, 0BSD, CC0-1.0, MIT-0,
Zlib, Unlicense, Unicode-3.0, or CDLA-Permissive-2.0. List them with:

```bash
cargo tree --format '{p} {l}'
```
