+++
title = "ADR-0003: Machine-bound sealed configuration store"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0003", "sealed-store", "config-enc", "machine-binding"]
verified = 2026-12-25
related = ["INDEX.md", "../architecture.md", "../security.md", "../man/brainmaker.env.md", "0001-no-compiled-endpoints-and-tls-base-urls.md"]
+++

# ADR-0003: Machine-bound sealed configuration store

## Context

`brainmaker` imports deployment URLs, route names, and OAuth2 client
credentials from a provisioning file on first run. Leaving those values in a
plain text file under the user's home directory would expose them to backups,
cloud-sync folders, stolen disks, and casual `grep` searches across the home
directory. At the same time, the binary runs unattended from hooks and
scheduled agents across macOS, Linux, and Windows without an interactive
passphrase prompt or platform keychain dependency.

## Decision

After validating a provisioning file, `brainmaker` seals the settings with
AES-256-GCM into `~/.brainmaker/confidential/config.enc` (mode `0600` inside a
`0700` directory, written through a temporary file and rename) and deletes the
plain provisioning file unless `--keep-config` is passed.

`secretstore` derives the file key with HKDF-SHA256 from two inputs: a secret
compiled into the binary from `BRAINMAKER_CONFIG_KEY` at build time, and a
salt read from the local machine by `secretstore::machine_identity`:

- On macOS, the platform UUID read through `/usr/sbin/ioreg`.
- On Linux, `/etc/machine-id`, falling back to `/var/lib/dbus/machine-id`.
- On Windows, `MachineGuid` read through `%SystemRoot%\System32\reg.exe`.

Both external commands are invoked by full path so a program earlier on `PATH`
cannot spoof the identity. When the operating system provides no machine
identifier (common in containers), `secretstore::machine_identity` falls back
to the home directory path and then to a constant, returning a `Binding` enum
value (added 2026-09-29). `brainmaker status` prints that binding as
`machine identifier`, `home directory path (weak)`, or `none (weak)`, and
importing on a weak binding prints a warning.

When `BRAINMAKER_CONFIG_KEY` is unset at build time, the binary uses a
published development key and `status` reports `key` as `development` instead
of `release`. `build.rs` emits `cargo:rerun-if-env-changed=BRAINMAKER_CONFIG_KEY`
so cached builds cannot ship a stale key. The release workflow fails if
`BRAINMAKER_CONFIG_KEY` is missing and builds dependencies first without the
secret set so dependency build scripts never see it. It also fails when the new
binary cannot open a store that the last published one sealed, unless the
repository variable `BRAINMAKER_CONFIG_KEY_CHANGED_IN` names the version being
built (added 2026-12-25).

## Consequences

A copy of `config.enc` taken from a backup, cloud-sync folder, or stolen disk
cannot be decrypted on another machine even with the binary, a reader without
the binary learns nothing, and `grep` across the home directory finds no URL or
credential. AEAD authentication also detects any modification to the header or
ciphertext before settings are read.

The store hides nothing from the employee who runs `brainmaker` on the bound
machine, because they hold both the binary and the machine identity. Every
endpoint and credential in a distribution must be treated as known to the
person who received it, with per-person client credentials revoked on the
server when someone leaves.

Rotating `BRAINMAKER_CONFIG_KEY` or changing any of the three machine-identity
fallback strings renders every existing `config.enc` unreadable and requires
every user to import a fresh provisioning file. On systems with a weak binding,
a copied store opens on another machine running the same binary (and, for the
home-path fallback, the same account path).

## Alternatives

Storing the provisioning file in plain text was rejected because backups,
synced home folders, and simple text searches would expose the client secret
and deployment URLs. Requiring an interactive password or OS keychain prompt
was rejected because `brainmaker` runs non-interactively in `SessionStart`
hooks and hourly agents.
