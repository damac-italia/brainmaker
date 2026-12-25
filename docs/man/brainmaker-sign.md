+++
title = "brainmaker-sign(1)"
kind = "man"
section = 1
aliases = ["brainmaker-sign", "keygen", "sign-content", "signing-key", "verify"]
verified = 2026-12-25
related = ["../INDEX.md", "../releasing.md", "../server-api.md", "../security.md", "brainmaker.md", "brainmaker.env.md"]
+++

# brainmaker-sign(1)

## NAME

brainmaker-sign - generate signing keys and sign brainmaker releases

## SYNOPSIS

`brainmaker-sign keygen <KEY-FILE>`

`brainmaker-sign sign <KEY-FILE|-> <MANIFEST-FILE> <ENVELOPE-FILE>`

`brainmaker-sign sign-content <KEY-FILE|-> <ARCHIVE> <HASH> <ENVELOPE-FILE> [SEQUENCE]`

`brainmaker-sign verify <ENVELOPE-FILE> <PUBLIC-KEY>...`

`brainmaker-sign -h | --help`

## DESCRIPTION

`brainmaker-sign` is the signing tool for software manifests, content releases, and removal keys. It is not part of the shipped `brainmaker` binary; a plain `cargo build` skips it. Build it with `cargo build --features sign --bin brainmaker-sign`, or run it with `cargo run --features sign --bin brainmaker-sign -- <COMMAND>`. The release workflow also publishes `brainmaker-sign-<version>-linux-x86_64`, so a deploy host can sign without a Rust toolchain. The tool uses `ring` for Ed25519, so signing needs no OpenSSL and works on macOS where the system LibreSSL does not sign Ed25519 reliably.

A key file holds a PKCS#8 Ed25519 private key as hexadecimal. Pass `-` in place of the key file to read the key from `BRAINMAKER_SIGNING_KEY` as hexadecimal. The release workflow uses that form, so the private key never reaches the runner's disk. An envelope is a JSON object with two strings: `payload`, the exact bytes that were signed, and `signature`, the signature in hexadecimal. The signature covers the bytes of the `payload` string as they stand, so key order and whitespace in the payload change the signature.

### keygen

`keygen <KEY-FILE>` writes a new PKCS#8 Ed25519 key as hexadecimal and prints its public key. On Unix the file is created exclusively with mode `0600` from the moment it exists, so no moment exists at which another account can read the key. Creation fails when anything exists at the path, a symbolic link included, so a key is never written through a link. The command prints the private key path, instructions for the one key list the key is for, and the public key line to add to `PUBLIC_KEYS` for software, `CONTENT_KEYS` for content, or `REMOVAL_KEYS` for removal orders.

The tool signs no removal order. `keygen` makes the removal key too: put its public key in `REMOVAL_KEYS`, and run `brainmaker admin retire` with the private key file on the administrator's machine. No command writes or removes that key file. The public key is public and belongs in the repository; keep each private key off every machine that serves the API and out of git.

### sign

`sign <KEY-FILE|-> <MANIFEST-FILE> <ENVELOPE-FILE>` reads the key and the software manifest, checks that `brainmaker` could use the manifest, signs its exact bytes, and writes the envelope to `ENVELOPE-FILE`. It prints the manifest and envelope paths, the public key, and the line `Serve <envelope> as {base}/software/brainmaker.`

The manifest must be valid JSON with a `version` string of 1 to 64 characters from ASCII letters, digits, dots, hyphens, and plus signs; a non-empty `platforms` object; and for each platform a `sha256` string of 64 hexadecimal characters. A manifest carries no URL: `brainmaker` derives the download address from its own base URL, and `sign-content` refuses a content release that carries a `url` field. A manifest with no platform or an invalid checksum is refused before anything is signed.

### sign-content

`sign-content <KEY-FILE|-> <ARCHIVE> <HASH> <ENVELOPE-FILE> [SEQUENCE]` reads the key and the archive, computes the archive's SHA-256, and signs a content release payload with `hash`, `sha256`, `size_bytes`, and `sequence`. `HASH` must be 8 alphanumeric ASCII characters. `SEQUENCE` must be a whole number; when it is absent the sequence is the time of signing in seconds since the Unix epoch. The archive must be non-empty and at most 512 MiB, the limit that every client applies. The payload carries no `url`, because the client derives the download address itself. The command writes the envelope to `ENVELOPE-FILE`, prints the archive path, byte count, SHA-256, sequence, destination, public key, and the instruction to publish the payload and signature with the archive so that `{base}/content/latest` returns both.

### verify

`verify <ENVELOPE-FILE> <PUBLIC-KEY>...` checks an envelope against one or more public keys, the way `brainmaker` checks it. Each public key must be 32 bytes of hexadecimal; the signature must decode to 64 bytes of hexadecimal. The command verifies the signature over the exact payload bytes and, on the first key that accepts, validates the payload and prints which key verified the envelope and whether the payload is a software manifest or a content release.

The payload shape is chosen by field: a payload with `platforms` is a software manifest, and one with `sha256` is a content release. A software manifest gets the checks of `sign`. A content release gets the checks of `sign-content`, and it also refuses a `url` field and a `sequence` that is not a whole number. A payload that carries neither `platforms` nor `sha256`, including a removal order payload, is refused. Neither key list is implied: pass the keys from `PUBLIC_KEYS` to check a manifest and those from `CONTENT_KEYS` to check a content release, because `verify` passes when any key given accepts. When no key accepts, the command exits 1 and says that every brainmaker carrying those keys would refuse the envelope.

### Key lists

The client trusts three separate lists: `PUBLIC_KEYS` for software manifests, `CONTENT_KEYS` for content releases, and `REMOVAL_KEYS` for removal orders. Use one key for one list; the lists exist so that one capability is not the other. A content key signs what lands in `content/`, a software key signs what replaces the running executable, and a removal key can only order a removal. A manifest verifies when any listed key accepts it, and a build with an empty list refuses that kind of artifact. A build with no removal key obeys no removal order and reports `0 trusted removal key(s)` on the `status` signing line. A build job fails when `PUBLIC_KEYS` or `CONTENT_KEYS` is empty.

To rotate a key, generate a new pair, put the new public key first in the list and keep the old one, release, and remove the old key only once every client runs a binary that carries the new one. The old key signs everything, that release included, until the whole fleet holds the new one; [the release guide](../releasing.md#the-software-key) gives the order. Rotate the removal key when the administrator who holds it leaves: the file stays on that person's machine. Every command exits 0 on success and 1 on failure.

## OPTIONS

`-h`, `--help`
: Print the help text to standard output and exit 0. No arguments also prints the help text and exits 0.

There are no other options. Each command takes the exact number of operands shown in SYNOPSIS; a wrong count or an unknown command prints `error: unknown arguments; run brainmaker-sign --help` to standard error and exits 1. Pass `-` as a key operand to read the key from the environment.

## ENVIRONMENT

`BRAINMAKER_SIGNING_KEY`
: The PKCS#8 Ed25519 private key as hexadecimal, read when the key operand is `-`. An unset, empty, non-hexadecimal, or non-PKCS#8 value fails the command. The release workflow uses this form so the key never reaches the runner's disk.

## FILES

`KEY-FILE`
: Path to the PKCS#8 Ed25519 private key as hexadecimal, or `-` to read `BRAINMAKER_SIGNING_KEY`. `keygen` writes this file with mode `0600` on Unix.

`MANIFEST-FILE`
: Path to the software manifest JSON that `sign` checks and signs.

`ARCHIVE`
: Path to the content archive that `sign-content` digests.

`ENVELOPE-FILE`
: Path that `sign` or `sign-content` writes, and that `verify` reads. It holds a JSON object with the strings `payload` and `signature`.

## EXIT STATUS

`0`
: The command succeeded, or the help text was printed.

`1`
: The command failed. This covers unknown arguments, a missing or malformed key, an unusable manifest, an unreadable or empty archive, an archive larger than 512 MiB, an invalid hash or sequence, an unreadable or malformed envelope, a malformed signature or public key, a payload that fails validation, and an envelope that no given public key verifies.

## EXAMPLES

Generate a software signing key and print its public key:

```sh
cargo run --features sign --bin brainmaker-sign -- keygen signing.key
```

Sign a software manifest for publication:

```sh
cargo run --features sign --bin brainmaker-sign -- sign signing.key dist/manifest.json dist/manifest.signed.json
```

Sign a content archive with an explicit sequence:

```sh
cargo run --features sign --bin brainmaker-sign -- sign-content content-signing.key content.zip a377aa94 dist/content.json 1791300000
```

Verify a signed manifest against the public keys from `PUBLIC_KEYS`:

```sh
cargo run --features sign --bin brainmaker-sign -- verify dist/manifest.signed.json <PUBLIC-KEY>
```

Sign in the release workflow with the key in the environment:

```sh
BRAINMAKER_SIGNING_KEY="<hex-pkcs8-key>" cargo run --features sign --bin brainmaker-sign -- sign - dist/manifest.json dist/manifest.signed.json
```

## SEE ALSO

[brainmaker(1)](brainmaker.md),
[brainmaker.env(5)](brainmaker.env.md),
[the release guide](../releasing.md),
[the HTTP server API](../server-api.md),
[the security reference](../security.md),
[the documentation index](../INDEX.md)
