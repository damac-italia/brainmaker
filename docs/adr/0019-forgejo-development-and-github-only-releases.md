+++
title = "ADR-0019: Forgejo development and GitHub-only releases"
kind = "adr"
status = "accepted"
date = 2026-12-20
aliases = ["adr-0019", "forgejo-ci", "github-releases", "release-workflow"]
verified = 2026-12-22
related = ["INDEX.md", "../architecture.md", "../security.md", "../releasing.md", "../flow.md"]
+++

# ADR-0019: Forgejo development and GitHub-only releases

## Context

Day-to-day development, pull requests, and checks happen on the development forge, Forgejo, remote `origin`. GitHub, remote `github`, previously ran test-on-push, dependency-review, and Dependabot configuration, but no change is merged there. The release workflow is the only place that compiles and tests the code for macOS and Windows, because the Forgejo check runs on Linux alone.

Everything on `master` becomes public on GitHub at the next release, through `git push github master v<version>`, so no internal host, customer endpoint, or personal data may enter files or commit messages.

## Decision

Day-to-day development, pull requests, and zero-secret manual CI happen on Forgejo. `.forgejo/workflows/ci.yml` runs `tools/check` only when a person starts it, with `workflow_dispatch`, and names no secret, because an unreviewed branch can edit the workflow. It installs only what the runner's image lacks, builds the pinned `arch` CLI from the commit that `arch.toml` pins, over HTTPS from the forge that runs the job, and runs the gate on the `arch-ci` runner. That fetch signs in with the job's own token, in a step that runs git alone, so the build of `arch` never sees the token.

At the time of this decision, GitHub held only `.github/workflows/release.yml`. Its preflight stops before the long jobs when the tag and `Cargo.toml` disagree or `CHANGELOG.md` has no section for the version. It runs clippy and the tests on Linux, macOS, and Windows, with `--features sign`, before any build. It builds five targets natively: `darwin-arm64`, `darwin-x86_64`, `linux-x86_64`, `linux-arm64`, and `windows-x86_64`, with the two Linux targets on musl. It signs and publishes only on a `v*` tag push, so a run started by hand is an unsigned rehearsal on any ref. Release notes come from `CHANGELOG.md` through `tools/release-notes`, and the release is created from those notes.

The GitHub test-on-push workflow, dependency-review workflow, and Dependabot configuration were removed because nothing is merged on GitHub. The maintainer checks crate and action advisories before each release.

**Update (2026-12-22).** GitHub also runs `retry-release.yml` because a
hosted runner can be unavailable long enough for GitHub to cancel a job
before it starts. This workflow retries failed release jobs without changing
the checks or the rules for signing and publishing. It runs the retry script
from the default branch, not from the release ref, because it has permission
to rerun jobs.

## Consequences

The Forgejo check runs on Linux alone, so the GitHub release workflow is the only place that compiles and tests macOS and Windows code. A release run started by hand tests and builds but signs and publishes nothing. The release workflow learns no customer endpoint and publishes none, and the public release at a tag push carries everything on `master`, so internal hosts, customer endpoints, and personal data must stay out of files and commit messages.

## Alternatives

Keeping test-on-push, dependency-review, and Dependabot on GitHub was rejected because nothing is merged on GitHub. Running the checks on Forgejo alone for every platform was rejected because the Forgejo check runs on Linux alone and GitHub's release workflow is the only place that compiles and tests macOS and Windows. Signing on a manual run was rejected because no tag vouches for the version it would sign, so a manual run is an unsigned rehearsal.
