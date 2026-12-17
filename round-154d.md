# WrOS, Neon round 154d: narrow the MAJ-C-011 link fix

Your MAJ-C-011 fix (f11e3af9 on `neon/sweep-r154`) stops the outline from following links, which was
the right goal. But it makes `Project::load` fail for the **whole project** as soon as any linked file
or folder sits anywhere in it. A full test run outside your sandbox found two older tests that now
fail because of it:

- `ui_tests::wros_secondary_existing_symlink_and_hardlink_aliases_focus_the_owner` (`src/ui_tests.rs:9444`,
  fails at 9461: left `Secondary`, right `Editor`).
- `ui_tests::wros_pins_symlink_and_hardlink_aliases_read_the_unsaved_owner_not_a_stale_node`
  (`src/ui_tests.rs:10028`, fails at 9617-ish with `Option::unwrap()` on `None`).

Both put `notes/primary-symbolic-alias.md`, a symlink to a manuscript scene, in the project. WrOS
supports that on purpose: opening the alias opens its owner scene.

**Start from the current branch:** `git fetch origin neon/sweep-r154 && git checkout -B neon/sweep-r154 origin/neon/sweep-r154`.

## What the owner decided

1. **Never follow a linked folder.** Skip it while scanning (don't descend, don't list it), and keep
   opening the project. This is the part that stops the runaway scan in the finding.
2. **Skip a linked Markdown file whose target is outside the project.** Resolve it with
   `fs::canonicalize`; if the target isn't under the project root's canonical path (or can't be
   resolved), skip it. Never read or write the outside file.
3. **Keep a linked Markdown file whose target is inside the project** working exactly as before
   round 154, so both tests above pass again unchanged.
4. A skipped link never stops the project from opening. No error for it.

Apply the same rules in `list_tree` and `tree_entries` so they agree with `scan`. Keep iCloud
placeholders as they were.

## The test

Rework `linked_chapter_is_never_followed` in `crates/grimoire-core/src/project.rs`:
- the self-linked folder: `Project::load` succeeds, returns promptly, and no node path goes through
  the link;
- the outside linked scene: `Project::load` succeeds, the link is not a node, and the outside file's
  bytes are unchanged;
- add a case: a symlink in `notes/` to a scene in `manuscript/` still loads as before.

Fix the help line f11e3af9 added to `assets/help/02-the-outline.md` so it says what happens now, in
the help's plain style, e.g. "A linked folder is never opened, and a linked file that points outside
your project is left out."

## Rules

`project.rs` is shared with upstream Grimoire: keep the change as small as you can, bug fix only, no
restructuring. One commit, subject `Narrow MAJ-C-011: skip linked folders and outside links, keep
in-project aliases`. No saved-format changes, no new dependencies.

**Building:** `cargo test -j2 -p grimoire-core --lib project` (`CARGO_TARGET_DIR=/tmp/target-r154d`,
`CARGO_INCREMENTAL=0`, debug info off) only if `df -h /` shows at least 1.5 GB free; paste the last
lines. Don't try to link the `grimoire-tui` test binary. Delete the target dir before packaging.

Deliver `WrOS-Neon-result-r154d.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r154..HEAD`. No credentials.
