+++
title = "ADR template"
kind = "template"
aliases = ["adr-template"]
verified = 2026-12-20
related = ["INDEX.md"]
+++

# ADR-NNNN: Short imperative or noun title

Copy this file to `NNNN-kebab-case.md` using the next contiguous four-digit
number, replace `kind = "template"` with `kind = "adr"`, add
`status = "proposed"` (or `"accepted"`) and `date = YYYY-MM-DD`, and register
the new entry in [INDEX.md](INDEX.md).

## Context

State the technical problem, constraints, and existing codebase facts that force
a decision. Keep it concrete and free of hindsight.

## Decision

State the chosen rule or design in direct sentences. Name how it is enforced
(mechanical check, formatter/linter, or review).

## Consequences

Describe both what improves and what new cost, limit, or migration work this
decision introduces.

## Alternatives

Briefly explain the main alternatives that were evaluated and why they were not
chosen.
