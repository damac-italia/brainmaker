+++
title = "ADR-0020: Skill links follow the content"
kind = "adr"
status = "accepted"
date = 2026-12-22
aliases = ["adr-0020", "skill-links", "refresh-skills"]
verified = 2026-12-22
related = ["INDEX.md", "../architecture.md", "../flow.md", "../security.md", "../man/brainmaker.md", "0010-root-binary-copy-and-whole-file-claude-bridge.md", "0013-advisory-run-locks-and-swap-recovery.md", "0014-outbox-push-inside-sync-and-upload-boundary.md", "0015-single-binary-admin-commands-and-issuer-role-check.md"]
+++

# ADR-0020: Skill links follow the content

## Context

`sync` replaces the content directory on each release, but only `link` created
the symbolic links from `~/.claude/skills` into the shipped skills, and a
machine runs `link` once at installation. A skill that a later release adds
therefore never reached Claude on that machine, and a skill that a release
drops left a dead link behind.

## Decision

`sync` removes each link under `~/.claude/skills` that points into the content
directory whose skill the content no longer ships, then links each new skill
under the same rules as `link`: a real directory at the skill name and a link
to another target stay untouched. It does this after a content step that
updated the content or found it current, and before the outbox steps. It does
not run the step after a content step that failed, was `Busy`, or was
`Unreachable`. A machine that is behind catches up on its first `sync` after
the program update. `commands::sync::skills_step` runs the step,
`link::refresh_skills` performs the refresh, and `link::skills::prune_skills`
removes the stale links.

`sync` refreshes the links only where `link::bridge::hook_runs` finds the
`SessionStart` hook of this root in `~/.claude/settings.json`. The
administrator's machine has no such hook and gets no skill link. `sync` never
writes `settings.json` or `CLAUDE.md`. `link` also removes a link into the
content whose skill the content no longer ships.

`link::refresh_skills` holds the install lock `.lock` while it runs. When
another run holds the lock, `sync` skips the step without waiting, because that
run is swapping the content and refreshes the links itself.

`commands::sync::skills_step` prints `Linked the skill <name>.` or
`Unlinked the skill <name>.` for each change and prints nothing otherwise.
`--quiet` hides these lines. A failure prints `notice: cannot link the skills: ...`,
which `--quiet` also hides, and never changes the exit code. No run-log event
and no diagnostic report field record the step.

## Consequences

Linked machines receive a new skill and lose the link to a dropped skill on the
next `sync` with the new program, with no second `link`. The same signed
content already controls the linked skills and the briefing, so the content key
holder gains no new power.

- If the hook command changes form, `link::bridge::hook_runs` must accept the
  old and the new form. A check that accepts only the new form leaves
  installed machines with no new skill until `link` runs again.
- A run that finds the lock taken leaves the links to the other run.
- A failed refresh is only a notice, so `admin diagnose` cannot see it.

## Alternatives

Asking users to run `link` again was rejected because a machine runs `link`
once, and a manual step for every new skill leaves installed content without
its skills in Claude.

One symbolic link for the whole `~/.claude/skills` directory was rejected
because that directory also holds the user's own skills, so the link would take
them over.
