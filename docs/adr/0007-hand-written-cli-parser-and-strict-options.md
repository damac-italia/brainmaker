+++
title = "ADR-0007: Hand-written CLI parser and strict options"
kind = "adr"
status = "accepted"
date = 2026-08-07
aliases = ["adr-0007", "cli-parser", "strict-options", "no-clap"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../server-api.md", "../man/brainmaker.md"]
+++

# ADR-0007: Hand-written CLI parser and strict options

## Context

The crate keeps its dependency set small, and `brainmaker` parses its command line in the `cli` module without a command-line parsing dependency such as `clap`. The parser recognizes commands, options, and value options, and prints its own help text. The repository records no separate rationale for omitting `clap` beyond keeping the dependency set small and avoiding a dependency for CLI parsing.

Earlier versions accepted options that had no effect for the chosen command, and accepted the next argument as a value even when it started with a hyphen. An option that was accepted and ignored let the user believe it took effect.

## Decision

`cli` parses command lines by hand through `cli::parse` and `cli::parse_option`, with `cli::value_of` reading the values of `--config`, `--dir`, `--claude-dir`, `--agent-dir`, `--url`, `--key`, `--limit`, and `--client`. The crate has no `clap` dependency, and the parser and its tests live in this crate.

`cli::check_options` holds one row per option, with the commands it applies to, matching the "Applies to" column of the option table in [brainmaker(1)](../man/brainmaker.md). An option given with another command fails the run, for example `sync --check`. A value option given twice fails and names the flag, while a switch given twice stays valid. A value that starts with a hyphen fails, so `uninstall --dir --yes` no longer takes `--yes` as the root. A hint to write `./<value>` appears only for a flag that takes a path, not for `--url`.

Parser tests cover these refusals and parse the command lines that the `SessionStart` hook and the LaunchAgent run.

## Consequences

A script that passed a harmless extra option now fails and must drop it. The crate keeps its dependency set small, and the parsing code and its tests stay in this repository. An option that has no effect with a command no longer lets the user believe it took effect.

## Alternatives

Accepting an option and ignoring it was the earlier behavior and was rejected because it let the user believe it took effect.
