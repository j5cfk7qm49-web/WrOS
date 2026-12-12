# WrOS round 107, job A: Brain session 10, the terminal Outline on placements

You work alone in the git worktree `/home/claude/wt-a` on branch `neon/brain-s10-r107`, cut from
`sprint/brain-build` at `b3b1a75`. Commit there. Push nothing, open no PR, touch no other worktree.
Do not call any `mcp__hearthbot__` tool. Never put credentials anywhere.

## Read first

`AGENTS.md`, `CLAUDE.md` (the help rule), and the approved design
`docs/superpowers/specs/2026-12-11-brain-outliner-design.md`: "What a writer can do", "What Loro
keeps", "Placement and deletion", "Today's notes and Go back", "Build order" (your row is session
10) and "Contracts for parallel sessions". Sessions 1 to 9 and 14 to 16 are merged on your base
(`crates/grimoire-brain/src/graph/`). The graph code is a reference model; nothing in the running
app publishes or reads graph commands yet (`PagedLoroStore::prepare_graph` and `graph_history` in
`crates/grimoire-brain/src/loro_store/graph.rs` exist but have no production caller).

## Your session

Session 10: "Terminal Outline navigation, editing and placement actions. Tests prove: at 80x24,
existing keys and placement actions work, focus returns correctly, and drafts survive save errors
and graph changes."

Build it in two layers, each its own commit or series of commits, each green:

1. **Brain crate.** Give `PagedBrain` (`crates/grimoire-brain/src/bounded_store.rs` and a new
   sibling module you own, e.g. `bounded_store/placements.rs`) the placement operations the design
   needs: place an existing item under a parent at a position, move a placement (indent, outdent,
   reorder), remove one placement with Undo, delete an item everywhere (with its placement count
   available beforehand), restore, list an item's locations with a route back to each, and list
   Unfiled. Publish each user command once, through the session 1 envelope with its v1 mirror
   members so Go back still reads the outline (design: "Today's notes and Go back"), using the
   session 2 commands in `graph/items/commands.rs`. Reads used by the Outline must reflect shared
   placements: a child placed under a shared parent appears wherever that parent is unfolded.
   Keep existing behaviour for a library that has never published a graph command until the
   first such command. Add `crates/grimoire-brain/tests/graph_outline.rs`.
2. **Terminal Outline.** In `src/app/outline.rs` and `src/app/outline/` wire the design's keys:
   Place existing item... (action menu and `Ctrl-K`, picker by title or ID, then a position),
   `i` locations, `Delete` removes this placement at once with Undo, `Shift-Delete` opens Delete
   item everywhere... with the item and its placement count, a removal preview naming a shared
   parent, Unfiled, and the existing browse keys (`↑/↓/←/→`, `Enter`, `Tab`, `Shift-Tab`,
   `Shift-↑/↓`, `n`, New child..., `t`, `p`). A draft keeps its item, placement context and base
   revision through focus changes; a failed save keeps the draft; a moved, changed or deleted
   target asks before writing. Stale routes fall back to the closest surviving ancestor.

Update the help in the same commits (CLAUDE.md's table: `24-every-key.md`, `27-the-menu.md`, the
Outline topic, `help_context`), so the help tests stay green.

## Off limits

The lock, sign-in, installer, updater, anything run as root, `os/scripts/*`, `flake.lock`, CI
workflows, new crates, `Cargo.lock` unless unavoidable (say why). Do not change shared contract
types in other sessions' modules, `graph/publication.rs`, the v1 format or the envelope. If you
truly need a contract change, make the smallest additive one, mark it
`// CONTRACT CHANGE (round 107)` and list it first in your report. No graphical (Sway) work; the
graphical treatment is session 17. Saved data must never be lost or silently rewritten, and the
previous release must still read what this writes.

## Environment

Ubuntu 24.04, 4 CPUs shared with another job, no KVM (no VM tests). Use
`cargo +1.100.1` (installed), `CARGO_TARGET_DIR=/home/claude/target-a`, `CARGO_BUILD_JOBS=2`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`. The app crate is `grimoire-tui` (root
package). Build deps are installed. Run long commands with a generous timeout. Never pipe a check
whose exit code matters.

## Checks and delivery

Test each behaviour red then green. Before finishing run, without pipes:
`cargo +1.100.1 fmt --all`, `cargo +1.100.1 clippy -p grimoire-brain -p grimoire-tui --all-targets --locked -- -D warnings`,
`cargo +1.100.1 test -p grimoire-brain --locked`, `cargo +1.100.1 test -p grimoire-tui --locked`.
Write `/home/claude/round-107/report-a.md`: what you built, commits, test counts and results
(including any failure you could not fix, with the log tail), every file outside your own that you
touched and why, contract changes, what is left for a later session, and notes for the integrator.
Your final message is a short summary of that report.
