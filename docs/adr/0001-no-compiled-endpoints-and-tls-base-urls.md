+++
title = "ADR-0001: No compiled endpoints and TLS base URLs"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0001", "no-compiled-endpoints", "tls-base-url", "url-origin-parser"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../security.md", "../man/brainmaker.env.md", "0004-client-credentials-token-exchange.md"]
+++

# ADR-0001: No compiled endpoints and TLS base URLs

## Context

`brainmaker` ships to operator laptops and talks to a server whose address is specific to each deployment. A URL compiled into the binary or published with a release would put a deployment's layout into the repository and into release artifacts. The binary also sends a client secret to the token endpoint and a bearer token on every API request, so a plain-HTTP base URL on a routable address would expose those credentials on the network.

The provisioning file is the only source of endpoints, and every route name is configurable. The test suite checks the source files and the help text for compiled endpoints, and the URL policy applies to `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`, and `--url`.

## Decision

No endpoint is compiled into the binary, and no URL leaves this repository in either direction. Every URL arrives in a provisioning file. `config::tests::no_endpoint_is_compiled_into_this_module` reads `config.rs` and each production file below `config/` at compile time and fails when a scheme is followed by a host character outside the test module. `auth::tests::no_endpoint_is_compiled_into_this_module` does the same for `auth.rs`, and `cli::tests::the_help_text_names_no_endpoint` does the same for the help text.

The release publishes no URL either. The manifest carries a version and one SHA-256 per platform, and the client derives the download address from its own base URL and `BRAINMAKER_SOFTWARE_BINARY_PATH`. All ten route names are configurable, so a deployment that sets every route key keeps its whole URL layout out of the repository, out of the workflow logs, out of the release notes, and out of the release assets.

A base URL must use TLS unless it names this machine. `url::check_base_url` requires `https://` because the binary sends the client secret to the token endpoint and the bearer token on every API request. It allows `http://` only when the host is `localhost` or a loopback address, because the credential then never reaches the network. The rule covers `BRAINMAKER_API_BASE`, `SWETSI_JWT_ENDPOINT`, and `--url`, so `--url http://localhost:8080` still works for a local test server.

One parser reads every URL origin. `url::parse` returns the scheme, the host, and the port, and fills the port in from the scheme. `url::check_base_url` uses it for both base URLs, so the TLS rule reads a parsed origin rather than a string prefix. Filling in the port makes a URL with an explicit default port compare equal to the same URL without it. The parser handles only `http` and `https` and rejects every other scheme.

## Consequences

A fresh binary cannot do anything on its own, and the first run must find a provisioning file. A staging server on plain HTTP and a routable address no longer works, and an operator must give it a certificate or run it on the loopback interface. The served file names must match the configured route, and moving the binaries to a different path means issuing a new provisioning file rather than editing one manifest.

`brainmaker` carries a small URL parser rather than a dependency, and its tests live in this crate.

## Alternatives

An earlier design put a `url` in each manifest entry and compared its origin against the base URL. Deriving the download address from the base URL cannot name another host at all, so that comparison had nothing left to reject and was removed.

Reading the TLS scheme from a string prefix was rejected in favor of one parsed origin, which also drops userinfo and fills in the default port.
