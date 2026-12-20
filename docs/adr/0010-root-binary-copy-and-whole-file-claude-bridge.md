+++
title = "ADR-0010: Root binary copy and whole-file Claude bridge"
kind = "adr"
status = "accepted"
date = 2026-09-07
aliases = ["adr-0010", "root-binary-copy", "claude-bridge", "atomic-claude-files"]
verified = 2026-12-20
related = ["INDEX.md", "../architecture.md", "../flow.md", "../man/brainmaker.md", "0011-hourly-macos-launchagent.md"]
+++

# ADR-0010: Root binary copy and whole-file Claude bridge

## Context

Nothing puts `brainmaker` on `PATH`, and the install instructions tell the reader to delete the unpacked archive. `link` therefore copies the running binary to `<root>/bin/brainmaker` and writes that full path, quoted, into the hook, along with `--dir <root>`. The hook and the LaunchAgent both hand that command to a shell.

`link` and `unlink` also edit two files that belong to the user: `~/.claude/settings.json` and `~/.claude/CLAUDE.md`. A partial write there would lose the user's own hooks or text. Later changes on 2026-09-28 tightened marker handling, single hook entry removal, and whole-file writes.

## Decision

`link` copies the running binary to `<root>/bin/brainmaker` and writes that full path, quoted, into the hook, along with `--dir <root>`. `link::command_prefix` writes each path as one double-quoted word, with a backslash before `$`, the backtick, `"`, and `\`. Every other character stays as it is, so a decomposed accent reaches the shell as its bytes. A path that holds a control character is refused, because no quoting carries a line break through both a shell and a property list.

`selfupdate::apply` replaces the installed copy as well, whenever it is a different file from the one that ran. "Different file" is decided by `link::same_file`, which canonicalizes both paths, not by comparing the two strings. A string comparison deleted the installed binary when `link` ran through a symbolic link to it: the paths differed, the removal succeeded, and the copy then failed with `No such file or directory`.

The copy lands beside the target under a temporary name and is renamed over it. Writing into a file that is being executed fails with `ETXTBSY` on some systems, and a rename leaves a running old copy holding its own inode.

`link` and `unlink` replace `~/.claude/settings.json` and `~/.claude/CLAUDE.md` whole or not at all. Each file is written to a temporary file beside it and renamed over it, and the mode of an existing file is kept. When the path is a symbolic link, the file it names is replaced and the link stays. A file that exists but cannot be read as text stops the run, because treating it as empty would replace text that was never read. `CLAUDE.md` must hold no marker, or one start marker followed by one end marker. Any other shape stops the run, because a guess at which markers belong together would delete the user's text.

In `settings.json`, `unlink` removes single hook entries whose command ends with `# brainmaker-link`, and removes a group only when that removal emptied it. `serde_json` is built with `preserve_order`, so the file keeps the key order the user wrote.

## Consequences

Two copies of the binary exist, and a `self-update` run from a third location updates both of them rather than one. A damaged marker pair needs a manual fix before `link` or `unlink` runs again. Whole-file writes keep the user's hooks, text, file mode, key order, and symbolic link in place when a run stops part-way.

## Alternatives

Writing into the Claude files in place was rejected because a partial write would lose the user's own hooks or text. Treating an unreadable file as empty was rejected because it would replace text that was never read. Guessing which markers belong together was rejected because it could delete the user's text.

Comparing the running binary and the installed copy as path strings was rejected because it deleted the installed binary when `link` ran through a symbolic link to it. Writing over a running executable was rejected because it fails with `ETXTBSY` on some systems, so the copy is staged beside the target and renamed over it.
