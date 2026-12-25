+++
title = "brainmaker.env(5)"
kind = "man"
section = 5
aliases = ["brainmaker.env", "provisioning", "config-file", "routes", "credentials"]
verified = 2026-12-25
related = ["../INDEX.md", "../guide.md", "../releasing.md", "../server-api.md", "../security.md", "brainmaker.md", "brainmaker-sign.md"]
+++

# brainmaker.env(5)

## NAME

brainmaker.env - provisioning file format for brainmaker

## SYNOPSIS

`brainmaker.env`, `.brainmaker.env`, or a path named by `--config <PATH>` or `$BRAINMAKER_CONFIG`

## DESCRIPTION

A provisioning file carries the API base URL, the OAuth2 endpoint, the client credentials, and the route names that one machine needs. `brainmaker` reads it once, validates it, seals it into `~/.brainmaker/confidential/config.enc`, and removes the original unless `--keep-config` is given. The binary carries no endpoint and no credential, so the file is the only source of an initial configuration. A machine with no sealed store and no provisioning file that supplies a base URL fails to start.

The file is UTF-8 text of `KEY=VALUE` lines, read up to 64 KiB (65536 bytes). A file larger than that limit fails before parsing. The parser skips blank lines and lines that start with `#` after trimming. It accepts and strips an `export ` prefix. A line with no `=` fails. The key is trimmed and must be non-empty and made of ASCII letters, digits, underscores, and dots. The value is trimmed; one pair of matching `"` or `'` around it is stripped. An empty key, or a key outside that character set, fails. A file with no `KEY=VALUE` line fails. An unknown key is kept and stored, so a file written for a later version round-trips through the sealed store. An empty value counts as absent when a key is read.

An error names a line by its number and gives the reason. It prints no text of the line, because a client secret can wrap onto a line of its own. An error about a base URL, a credential, or a route names the key and does not print the value.

An import logs one warning for each line whose key this version does not know. The warning names the file and the line number, and prints neither the key nor the value, because the line can be the rest of a client secret that wrapped: the part before its first `=` then reads as a key, and the stored secret is cut short. Compare the line with the file that the administrator sent, or ask for a new one. The import succeeds, the unknown key is stored, and the file is removed as usual. The keys in the table under [Keys](#keys) give no such warning, and neither does `SWETSI_API_BASE`, the old name of `BRAINMAKER_API_BASE`. A run that reads the sealed store or the environment logs none. The warning goes to standard output, or to standard error with `--json`, and `--quiet` suppresses it.

### Validation and import

The file is validated before the sealed store is written. A file that fails leaves the previous store and the file itself untouched. Validation checks the URL rules of the base keys, the all-or-none credential set, the credential character rules, and the route rules. A file that passes is sealed into `~/.brainmaker/confidential/config.enc`. The import then reads the store back, and removes the original only when the store opens and holds the same settings, unless `--keep-config` is given. When the store does not read back, the run fails and the file stays. Run `brainmaker` again and name the file with `--config`, because the working directory is no longer searched once `config.enc` exists. A provisioning file at the path of `config.enc` or `config.tmp` itself is refused before anything is written. With `--keep-config` the run logs a warning that the file still holds the client secret, on every run; without it, a warning is logged if the file cannot be removed, and the run continues because the settings are already stored. A `status` run reports `imported from <path> (the file was removed)` or `imported from <path> (the file is still there)` after an import.

`brainmaker` searches for a provisioning file in this order and imports the first hit:

1. `--config <PATH>`. A path that is not a file is an error, not a silent skip.
2. `$BRAINMAKER_CONFIG`. An empty value counts as absent, and a path that is not a file is an error.
3. `brainmaker.env`, then `.brainmaker.env`, next to the running binary.
4. `brainmaker.env`, then `.brainmaker.env`, in the working directory, on the first run only.

The working directory is searched only while no sealed store exists. Once `config.enc` exists, the `SessionStart` hook runs inside whatever project is open, and a `brainmaker.env` there must not replace the sealed settings or be deleted by an import. `brainmaker` never reads a bare `.env`, so running it inside another project cannot import and delete that project's file. To change endpoints later, use steps 1 to 3: issue a new file next to the binary or name it with `--config` or `BRAINMAKER_CONFIG`; the next run imports it, overwrites the sealed store, and removes the file.

### Keys

| Key | Rule |
|---|---|
| `BRAINMAKER_API_BASE` | Required. Must be an `https://` URL with a host, and carry no surrounding whitespace. `http://` is accepted only when the host is `localhost` or a loopback address. A trailing slash is accepted and stripped by the client. |
| `SWETSI_JWT_ENDPOINT` | Base of the OAuth2 routes. The same URL rule applies. A trailing slash is accepted and stripped. Required when the credential keys are set. |
| `SWETSI_CLIENT_ID` | Client identifier. Printable ASCII, and no colon, because HTTP Basic separates the two values with one. |
| `SWETSI_CLIENT_SECRET` | Client secret. Printable ASCII. |
| The ten `*_PATH` keys | Optional. Each is a route under its base URL. A value holding `://`, a `..` segment, or a space fails. A leading `/` is stripped. |
| `SWETSI_TOKEN` | Refused. The key names the static token that earlier versions read. A file that carries it, and none of the three credential keys, fails with a message that asks for a new file. |
| `SWETSI_API_BASE` | Refused. The key is now `BRAINMAKER_API_BASE`. A file that carries the old name and not the new one fails, and the error names the new key. |

The URL rule accepts `http` and `https` with a scheme and a host, and rejects any other scheme, a missing host, or a port that is not a number. A plain `http://` URL is accepted only when the host is `localhost` or a loopback IP address, including a bracketed IPv6 loopback; userinfo does not change the comparison. The check exists because `brainmaker` sends the client secret and a bearer token on its requests.

Key names carry two prefixes, because the two hosts can differ. `SWETSI_` names the service that issues the token: `SWETSI_JWT_ENDPOINT`, `SWETSI_CLIENT_ID`, `SWETSI_CLIENT_SECRET`, and `SWETSI_TOKEN_PATH`. `BRAINMAKER_` names the service that serves the content and the software.

There is no default for `BRAINMAKER_API_BASE` or the three credential keys; `SWETSI_JWT_ENDPOINT` has no default and is required when the other two credential keys are set. The three credential keys are supplied together or not at all. An empty value counts as absent, so `SWETSI_CLIENT_SECRET=` is the same as an absent line. A half-configured file fails and names the missing keys. None of the three means `brainmaker` sends no `Authorization` header, which suits a local test server. The client identifier must hold only printable ASCII and no colon; the client secret must hold only printable ASCII.

### Route names

Ten more keys name the routes. Each one is optional, and an absent key takes the generic default below. Set all ten to keep the route names of a deployment out of the public repository.

| Key | Default | Joins |
|---|---|---|
| `SWETSI_TOKEN_PATH` | `oauth2/token` | `SWETSI_JWT_ENDPOINT` |
| `BRAINMAKER_CONTENT_LATEST_PATH` | `content/latest` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_CONTENT_ARCHIVE_PATH` | `content/{hash}.zip` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_SOFTWARE_MANIFEST_PATH` | `software/brainmaker` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_SOFTWARE_BINARY_PATH` | `software/brainmaker-{version}-{platform}{ext}` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_OUTBOX_PATH` | `outbox`, then `/<note name>` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_WHOAMI_PATH` | `whoami` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_DIAGNOSTICS_PATH` | `diagnostics` | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_ADMIN_OUTBOX_PATH` | `admin/outbox`, and the acknowledgement at `/ack` under it | `BRAINMAKER_API_BASE` |
| `BRAINMAKER_ADMIN_CLIENTS_PATH` | `admin/clients`, and under it one sync log at `/<client_id>/syncs` and the diagnostics of one client at `/<client_id>/diagnostics` | `BRAINMAKER_API_BASE` |

No package carries the two admin keys, the administrator's included, so the admin commands use the defaults. Set a key only for a server that names the admin routes differently. The removal report goes to `/removal` under the diagnostics route, and the removal of one client at `/<client_id>/removal` under the admin clients route.

`brainmaker` substitutes `{hash}`, `{version}`, `{platform}`, and `{ext}` in a route. `{ext}` is `.exe` on Windows and empty everywhere else. A route is a path under its base URL, never a whole URL. A value that holds `://`, a `..` segment, a space, or a character outside printable ASCII fails at load. A leading `/` is accepted and stripped. An empty route fails.

## OPTIONS

`--config <PATH>`
: Import the provisioning file at `PATH` instead of searching. A path that is not a file is an error.

`--keep-config`
: Leave the provisioning file in place after the import and log a warning that it still holds the client secret.

`--dir <PATH>`
: Use `PATH` as the root instead of `~/.brainmaker`, which moves the sealed store under that root.

`--url <URL>`
: Override the base URL from the provisioning file, the environment, or the sealed store. The same TLS rule applies. `uninstall` rejects `--config`, `--keep-config`, and `--url` with `<flag> has no effect with uninstall, which loads no settings`.

## ENVIRONMENT

Each provisioning key can also be set in the environment. An environment variable overrides the sealed value for its own key, and the same validation rules apply to it. The empty value counts as absent and a value is trimmed. `brainmaker` checks the merged set, so an environment variable can complete a stored credential, and an environment variable alone cannot leave one half configured. Precedence for the base URL, strongest first: `--url`, then the environment, then the sealed store.

`BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`, `SWETSI_CLIENT_ID`, `SWETSI_CLIENT_SECRET`
: Override the four base and credential keys of the sealed store.

`SWETSI_TOKEN_PATH`, `BRAINMAKER_CONTENT_LATEST_PATH`, `BRAINMAKER_CONTENT_ARCHIVE_PATH`, `BRAINMAKER_SOFTWARE_MANIFEST_PATH`, `BRAINMAKER_SOFTWARE_BINARY_PATH`, `BRAINMAKER_OUTBOX_PATH`, `BRAINMAKER_WHOAMI_PATH`, `BRAINMAKER_DIAGNOSTICS_PATH`, `BRAINMAKER_ADMIN_OUTBOX_PATH`, `BRAINMAKER_ADMIN_CLIENTS_PATH`
: Override one route each, under the same rules and defaults as the provisioning keys.

`BRAINMAKER_CONFIG`
: Path of the provisioning file to import. A path that is not a file is an error.

`BRAINMAKER_CONFIG_KEY`
: Build-time only. Seals the stored settings. A build that leaves it unset uses a published development key. It is never stored in the repository.

`SWETSI_TOKEN` and `SWETSI_API_BASE`
: Refused in the environment under the same rules as in a file: `SWETSI_API_BASE` fails when `BRAINMAKER_API_BASE` is absent, and `SWETSI_TOKEN` fails when none of the three credential keys is present.

## FILES

`~/.brainmaker/confidential/config.enc`
: The sealed store that holds the validated provisioning settings. Later runs read it and need no provisioning file.

`~/.brainmaker/confidential/config.tmp`
: The temporary file of an import, beside the store.

`brainmaker.env`, `.brainmaker.env`
: The two names searched next to the running binary, and in the working directory on the first run only.

## EXIT STATUS

`0`
: The provisioning file was read, validated, sealed, and removed or kept as asked, and the command continued.

`1`
: The provisioning file could not be read, is larger than 64 KiB, has a malformed line or key, has no `KEY=VALUE` line, lacks a usable `BRAINMAKER_API_BASE`, fails the URL rule, has a half-configured credential, holds a refused legacy key, or fails a credential or route rule. The previous sealed store and the provisioning file stay untouched. An import whose new store does not read back also exits 1: the new store has then replaced the previous one, and the provisioning file stays. An unreadable, damaged, or unopenable sealed store also exits 1.

## EXAMPLES

A minimal provisioning file issued by an administrator:

```text
# brainmaker.env - issued by IT, do not share
BRAINMAKER_API_BASE=https://api.example.test/v1/brainmaker
SWETSI_JWT_ENDPOINT=https://api.example.test/swetsi/v1/
SWETSI_CLIENT_ID=the-issued-client-id
SWETSI_CLIENT_SECRET=the-issued-client-secret
```

The same file with quotes, an `export` prefix, and two route names:

```text
export BRAINMAKER_API_BASE="https://api.example.test/v1/brainmaker"
SWETSI_JWT_ENDPOINT='https://api.example.test/swetsi/v1/'
SWETSI_CLIENT_ID=the-issued-client-id
SWETSI_CLIENT_SECRET=the-issued-client-secret
BRAINMAKER_CONTENT_LATEST_PATH=state/current
BRAINMAKER_SOFTWARE_BINARY_PATH=releases/bm-{version}-{platform}{ext}
```

Import a file named explicitly instead of placing it next to the binary:

```sh
brainmaker --config ./brainmaker.env
```

Override the base URL for one run against a local server:

```sh
BRAINMAKER_API_BASE=http://localhost:8080/v1 brainmaker status
```

## SEE ALSO

[brainmaker(1)](brainmaker.md),
[brainmaker-sign(1)](brainmaker-sign.md),
[the user and administrator guide](../guide.md),
[the HTTP server API](../server-api.md),
[the security reference](../security.md),
[the architecture reference](../architecture.md),
[the release guide](../releasing.md),
[the documentation index](../INDEX.md)
