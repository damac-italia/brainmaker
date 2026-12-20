+++
title = "ADR-0004: Client-credentials token exchange"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0004", "client-credentials", "token-cache", "token-exchange"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../server-api.md", "../man/brainmaker.env.md", "0001-no-compiled-endpoints-and-tls-base-urls.md"]
+++

# ADR-0004: Client-credentials token exchange

## Context

Earlier versions carried a static bearer token in the provisioning file. That token stayed valid until an operator revoked it by hand. The provisioning file now carries a client identifier and a client secret instead, and the client exchanges them for a short-lived access token at the issuer.

The exchange adds a network dependency and a token cache to every run. The server expires the token after 10 minutes, and the token cache must not leave a usable bearer token on disk between runs.

## Decision

The provisioning file carries a client identifier and a client secret. `auth::bearer` exchanges them for an access token at `POST {jwt_endpoint}/oauth2/token`, and the server expires that token after 10 minutes. The client takes the lifetime from `expires_in` and cuts it to one hour. That value arrives from the network and is added to a clock reading, and the release profile sets `panic = "abort"`, so an unbounded sum could stop the process. A sum that the clock still cannot hold caches nothing.

The token lives in `TokenCache`, which one `Config` owns. The cache holds one token per scope, so one run fetches one `sync` token and reuses it for every read, and fetches an `outbox:write` token only when a note is ready to send. The cache never reaches the disk, so nothing on disk holds a usable bearer token between runs. The client stops using a token 30 seconds before it expires, so a request that starts near the boundary does not arrive with an expired token.

Each token request names one scope. A `sync` token therefore never carries the right to write a note, and an issuer client without `outbox:write` still syncs. The issuer answers `invalid_scope`, which `auth::TokenError::InvalidScope` carries, and only the push stops.

`provision::check_credential_set` requires all three credential keys (`SWETSI_JWT_ENDPOINT`, `SWETSI_CLIENT_ID`, and `SWETSI_CLIENT_SECRET`) or none, so a half-configured file fails at load rather than at the first HTTP 401. A source that still carries the static `SWETSI_TOKEN` key is refused.

## Consequences

Every run costs one extra HTTP request, the server must serve a token endpoint, and the provisioning file carries three credential keys rather than one. Keeping one token per scope avoids asking the issuer for `outbox:write` until a note is ready, and an issuer client without that scope can still sync.

## Alternatives

Keeping the static bearer token from earlier versions was rejected because it stayed valid until an operator revoked it by hand.
