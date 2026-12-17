# WrOS, Neon round 158: Brain queries, Study and tags

These batches were written by Astra (a separate reviewer) after a full scan of WrOS. They say "Codex
Astra" in places: the owner has given them to Neon, and Astra reviews your fixes afterwards. Ignore
any line about who runs GitHub VMs, which scripts to run on Windows, or who pushes: the coordinator
does all of that.

**Start from the current `origin/neon/sweep-r158`**:
`git fetch origin neon/sweep-r158 && git checkout -B neon/sweep-r158 origin/neon/sweep-r158`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`), then run
  `python3 -I tools/generate-keyboard-reference.py` and `python3 -I tools/check-wros.py`.
- Do not touch `apps/mobile`, `crates/grimoire-brain/src/storage.rs`, `bounded_store/` or
  `graph/bundle/` (held for a later decision).

**Saved formats:** do not add, remove or rename fields in anything WrOS saves. If a fix needs that,
stop on that finding and say so in the report instead.

**This is a queue.** Read `queue.md` on neon/prompts first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches in order and take as many findings as you can; package when done or near your limit. Some
findings may already be fixed: if so name the commit and test and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
Use `CARGO_TARGET_DIR=/tmp/target-r158`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
`CARGO_PROFILE_TEST_DEBUG=0`, `-j2`, and check `df -h /` first (under 1.5 GB free: don't build).
- Brain code: `cargo test -j2 -p grimoire-brain --features runtime --lib <test name>` (or `--test <file>`
  for its tests folder). Show each new test failing before its fix.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary. Delete `/tmp/target-r158`
  before you package. Never touch another session's `/tmp` folders.

Another Neon session works in `graph/edges`, `graph/items` fields and `graph/markdown` at the same time; another works on PDF and catalogue code. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r158.zip` (Python's `zipfile`) with `NEON_REPORT.md` (a table: finding id,
verdict, fix in a line, test, failure before the fix (as run, or as expected if you couldn't run it),
checks run) and `git format-patch origin/neon/sweep-r158..HEAD`. No credentials, and never ask for any.

# B12-query · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/query/check.rs, crates/grimoire-brain/src/graph/query/parser.rs, crates/grimoire-brain/src/graph/query/runner.rs, crates/grimoire-brain/src/graph/query/sql.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Round trip typed literals including malformed UTF-8 boundaries. Exercise both evaluators, pagination, join limit and cancellation after partial SQL setup. Never reuse foreign files.

Existing guards — legacy_queries_preserve_fts_ranking_and_raw_field_equality, compound_filters_joins_rules_subtags_and_negation_match_reference, typed_comparisons_and_sort_keys_match_domain_ordering

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-041 · Minor · Do not narrow a projected parent type through negation

crates/grimoire-brain/src/graph/query/check.rs:638 — infer_body_types

Failure case — return (?p) where placed(_, ?p, _), not item(?p). can return a root parent. The checker changes ?p from Parent to Item because of not item(?p), but the negative call does not bind ?p. The SQLite runner then tries to decode root as an Item and fails. Validate the negated call without changing the positive binding type. Keep the refinement for a positive item(?p) join, which does exclude root.

First regression — crates/grimoire-brain/src/graph/query/check.rs · rc36_cr250_041 — Do not narrow a projected parent type through negation. Exercise return (?p) where placed(_, ?p, _), not item(?p).

Change — Do not narrow a projected parent type through negation. Validate the negated call without changing the positive binding type.

### B · CR250-042 · Minor · Check comparisons after their positive bindings are known

crates/grimoire-brain/src/graph/query/check.rs:638 — infer_body_types

Failure case — return (?i) where ?i = ?v, item(?i), text(_, ?v). passes validation because neither variable has a type when the checker visits the comparison. SQL compilation then rejects the Item-to-Value comparison. Moving the comparison to the end already produces a validation error. Recheck comparisons against the final positive-binding types so clause order cannot change which queries validate.

First regression — crates/grimoire-brain/src/graph/query/check.rs · rc36_cr250_042 — Check comparisons after their positive bindings are known. Exercise return (?i) where ?i = ?v, item(?i), text(_, ?v).

Change — Check comparisons after their positive bindings are known. Recheck comparisons against the final positive-binding types so clause order cannot change which queries validate.

### B · CR250-044 · Minor · Reject malformed hash literals without panicking

crates/grimoire-brain/src/graph/query/parser.rs:1524 — decode_hash

Failure case — Quoted references can contain Unicode. A malformed hash can satisfy the byte-length check while a two-byte slice ends inside a character. The string slice then panics before the parser can report an invalid reference. Validate ASCII hex before slicing, or decode pairs from as_bytes() and reject non-hex bytes.

First regression — crates/grimoire-brain/src/graph/query/parser.rs · rc36_cr250_044 — Reject malformed hash literals without panicking. Exercise quoted references can contain Unicode.

Change — Reject malformed hash literals without panicking. Validate ASCII hex before slicing, or decode pairs from as_bytes() and reject non-hex bytes.

### B · CR250-045 · Minor · Make saved queries with note parents parse again

crates/grimoire-brain/src/graph/query/parser.rs:1535 — encode_stable_cell_ref

Failure case — A query with @parent:b-book parses, but stable rendering writes @parent:item:b-book. The parser passes item:b-book to NodeId::from_str, which rejects it. Markdown export writes that same query text. Render note parents as @parent:<node-id> and keep @parent:root unchanged. Leave the SQL parent encoding separate.

First regression — crates/grimoire-brain/src/graph/query/parser.rs · rc36_cr250_045 — Make saved queries with note parents parse again. Exercise a query with @parent:b-book parses, but stable rendering writes @parent:item:b-book.

Change — Make saved queries with note parents parse again. Render note parents as @parent:<node-id> and keep @parent:root unchanged.

### B · CR250-043 · Minor · Keep link literals typed when rendering a saved query

crates/grimoire-brain/src/graph/query/parser.rs:203 — label_for_cell

Failure case — With Book in the item catalog, value(?i, _, @link:b-book) renders as value(?i, _, @Book). The binder resolves @Book to an Item, not a Link value. The writer cannot save the rendered query again without fixing it. Keep the stable @link: spelling unless the label syntax can preserve the Link type.

First regression — crates/grimoire-brain/src/graph/query/parser.rs · rc36_cr250_043 — Keep link literals typed when rendering a saved query. Exercise with Book in the item catalog, value(?i, _, @link:b-book) renders as value(?i, _, @Book).

Change — Keep link literals typed when rendering a saved query. Keep the stable @link: spelling unless the label syntax can preserve the Link type.

### B · CR250-047 · Minor · Do not mark a final continuation page as the full result set

crates/grimoire-brain/src/graph/query/runner.rs:137 — is_authoritative_full_set

Failure case — For three matches with a page size of two, the second page contains only the third match. It has no next cursor and is not truncated, so is_authoritative_full_set() returns true. Preserve the starting offset and require offset zero for a single page to qualify. A caller that collects several pages can determine completeness from the collected result instead.

First regression — crates/grimoire-brain/src/graph/query/runner.rs · rc36_cr250_047 — Do not mark a final continuation page as the full result set. Exercise for three matches with a page size of two, the second page contains only the third match.

Change — Do not mark a final continuation page as the full result set. Preserve the starting offset and require offset zero for a single page to qualify.

### B · CR250-048 · Minor · Reject reuse of a seeded database path

crates/grimoire-brain/src/graph/query/runner.rs:382 — create_from_reference

Failure case — If one call seeds note A and a second call seeds only note B at the same path, both notes remain. The schema creation is idempotent, and the second transaction inserts B without removing A. A later read opened from either handle can then return mixed data with that handle's revision stamp. Require a fresh file for each seed and keep the file identity tied to its revision.

First regression — crates/grimoire-brain/src/graph/query/runner.rs · rc36_cr250_048 — Reject reuse of a seeded database path. Exercise if one call seeds note A and a second call seeds only note B at the same path, both notes remain.

Change — Reject reuse of a seeded database path. Require a fresh file for each seed and keep the file identity tied to its revision.

### B · CR250-049 · Minor · Enforce the configured SQLite progress interval

crates/grimoire-brain/src/graph/query/runner.rs:486 — run_sqlite_query

Failure case — Changing progress_interval_ops from 1 to 1000 has no effect. The runner starts a time-based watchdog, but it never reads the field or installs an instruction-based progress check. Install the progress check for execution and remove it before returning the caller's connection. The design calls for both progress and interrupt checks inside joins and sorts.

First regression — crates/grimoire-brain/src/graph/query/runner.rs · rc36_cr250_049 — Enforce the configured SQLite progress interval. Exercise changing progress_interval_ops from 1 to 1000 has no effect.

Change — Enforce the configured SQLite progress interval. Install the progress check for execution and remove it before returning the caller's connection.

### B · CR250-051 · Minor · Register cleanup before creating each rule's temp objects

crates/grimoire-brain/src/graph/query/runner.rs:811 — execute_staged_plan

Failure case — A scratch-space failure can leave a table behind and block retry on the same pinned connection. In an isolated SQLite 3.40.0 transaction, a three-page cap allowed CREATE TEMP TABLE _r_0 but rejected the following index. Increasing the cap and retrying then failed with table _r_0 already exists. With four pages, both original statements succeeded. The runner adds the drop statements only after both statements succeed. Register cleanup as each object is created, or make the setup atomic, so a partial setup does not poison the connection.

First regression — crates/grimoire-brain/src/graph/query/runner.rs · rc36_cr250_051 — Register cleanup before creating each rule's temp objects. Exercise a scratch-space failure can leave a table behind and block retry on the same pinned connection.

Change — Register each temporary object for cleanup immediately upon creation.

### B · CR250-056 · Minor · Apply the legacy FTS candidate cap in the reference evaluator

crates/grimoire-brain/src/graph/query/sql.rs:1775 — eval_legacy_reference

Failure case — With 129 live notes that match the same phrase, the reference engine can return all 129. SQLite keeps only the first 128 candidates by row ID before ranking, as the legacy search did. The new reference path ranks all matches before paging. Apply the legacy candidate selection before ranking in the reference path so the same saved search does not have a different result set depending on the engine.

First regression — crates/grimoire-brain/src/graph/query/sql.rs · rc36_cr250_056 — Apply the legacy FTS candidate cap in the reference evaluator. Exercise with 129 live notes that match the same phrase, the reference engine can return all 129.

Change — Apply the legacy FTS candidate cap in the reference evaluator. Apply the legacy candidate selection before ranking in the reference path so the same saved search does not have a different result set depending on the engine.

### B · CR250-053 · Minor · Reject conjunctions that exceed SQLite's join capacity

crates/grimoire-brain/src/graph/query/sql.rs:353 — compile_conjunction

Failure case — A query with 65 item(?i) clauses passes the default 128-clause limit and generates one join with 65 inputs. In an isolated SQLite 3.40.0 check, the generated query shape returned a row with 64 inputs and failed with at most 64 tables in a join at 65. Check the per-conjunction backend limit, including in the staged builder, or split the plan before execution.

First regression — crates/grimoire-brain/src/graph/query/sql.rs · rc36_cr250_053 — Reject conjunctions that exceed SQLite's join capacity. Exercise a query with 65 item(?i) clauses passes the default 128-clause limit and generates one join with 65 inputs.

Change — Reject conjunctions that exceed SQLite's join capacity. Check the per-conjunction backend limit, including in the staged builder, or split the plan before execution.

## Boundaries and checks

Round trip typed literals including malformed UTF-8 boundaries. Exercise both evaluators, pagination, join limit and cancellation after partial SQL setup. Never reuse foreign files.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B13-study · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/study/capture.rs, crates/grimoire-brain/src/graph/study/replay.rs, crates/grimoire-brain/src/graph/study/session.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Compare pinned revisions, filtered and full results, duplicate rows, empty cards, deleted notes and undo. Instrument once per distinct note, including child pagination.

Existing guards — conflicted_card_text_requires_conflict_review_before_grading_and_keeps_events, card_identities_survive_edits_reorders_and_old_grades_replay, source_capture_suppresses_accidental_cards_and_make_card_creates_linked_draft

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-074 · Minor · Keep source captures card-free after conflict resolution

crates/grimoire-brain/src/graph/study/capture.rs:378 — prepare_pick_card_set_for_versions

Failure case — If two replicas edit the same source capture, both edits can carry an explicitly empty card list. After merge, resolving the conflict to a quote such as Salinity :: 35 ppt runs the card parser and saves a new due card. The equivalent unconflicted capture edit leaves the list empty. Preserve capture suppression in the resolution path. If the resolver cannot identify a source capture from the available state, take an explicit capture-resolution mode or provide a capture-specific resolver. Keep card generation for ordinary card-note conflicts.

First regression — crates/grimoire-brain/src/graph/study/capture.rs · rc36_cr250_074 — Keep source captures card-free after conflict resolution. Exercise if two replicas edit the same source capture, both edits can carry an explicitly empty card list.

Change — Keep source captures card-free after conflict resolution. Preserve capture suppression in the resolution path.

### B · CR250-075 · Minor · Undo saved card definitions with the note text

crates/grimoire-brain/src/graph/study/replay.rs:55 — replay

Failure case — A graph-only undo can restore the previous note text but leave Study showing the answer from the undone edit. Use the graph replay's active operations for card definitions, and use the same rule in projection rebuild so both Study entry points agree.

First regression — crates/grimoire-brain/src/graph/study/replay.rs · rc36_cr250_075 — Undo saved card definitions with the note text. Exercise a graph-only undo can restore the previous note text but leave Study showing the answer from the undone edit.

Change — Undo saved card definitions with the note text. Use the graph replay's active operations for card definitions, and use the same rule in projection rebuild so both Study entry points agree.

### B · CR250-058 · Minor · Reject a StudyState from a different revision than the pinned read

crates/grimoire-brain/src/graph/study/session.rs:162 — open_from_read

Failure case — A card can appear due immediately after it was graded. If the caller keeps the pre-grade read but supplies a post-grade StudyState, the read still selects the card as due. The adapter then takes the card's new due_at and review count from the replay. The session reports the old revision but includes a due card whose due_at is after now. With the matching pre-grade state, the same read correctly returns an unscheduled card. Carry replay provenance into StudyState and check it before combining the two sources.

First regression — crates/grimoire-brain/src/graph/study/session.rs · rc36_cr250_058 — Reject a StudyState from a different revision than the pinned read. Exercise a card can appear due immediately after it was graded.

Change — Reject a StudyState from a different revision than the pinned read. Carry replay provenance into StudyState and check it before combining the two sources.

### B · CR250-059 · Trivial · Build each note's Study cards once per session

crates/grimoire-brain/src/graph/study/session.rs:162 — open_from_read

Failure case — With 32 due clozes on one note, study.card(key) builds all 32 card views for each key, for 1,024 card views in total. That repeats prompt copies and item-level checks. Cache the card views by item and reuse the projected child answer for that item. Keep emitting cards in the pinned read's due-key order.

First regression — crates/grimoire-brain/src/graph/study/session.rs · rc36_cr250_059 — Build each note's Study cards once per session. Exercise with 32 due clozes on one note, study.card(key) builds all 32 card views for each key, for 1,024 card views in total.

Change — Build each note's Study cards once per session. Cache the card views by item and reuse the projected child answer for that item.

### B · CR250-076 · Minor · Avoid rescanning the reference projection for each page of a child answer

crates/grimoire-brain/src/graph/study/session.rs:83 — resolve_child_answer_from_read

Failure case — If a card has 10,000 blank children followed by one usable answer, the 120-answer cap never stops the scan. The 64-row loop issues 157 page requests. Each reference request scans all placements and sorts the remaining matching siblings. That is at least 1.57 million placement inspections for one answer, before sorting or loading child items. Use an ordered range or a single traversal for the reference backend. Keep skipping blanks and duplicate placements so the final usable child still appears.

First regression — crates/grimoire-brain/src/graph/study/session.rs · rc36_cr250_076 — Avoid rescanning the reference projection for each page of a child answer. Exercise if a card has 10,000 blank children followed by one usable answer, the 120-answer cap never stops the scan.

Change — Avoid rescanning the reference projection for each page of a child answer. Use an ordered range or a single traversal for the reference backend.

## Boundaries and checks

Compare pinned revisions, filtered and full results, duplicate rows, empty cards, deleted notes and undo. Instrument once per distinct note, including child pagination.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B14-taxonomy · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/taxonomy/cycle.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Compare reachable diamonds, cycles, disconnected chains and incremental replay to the existing result. Count expansions on dead branches.

Existing guards — multiple_types_and_inferred_ancestry, diamond_inheritance_deduplicates_ancestors_and_tracks_routes, membership_edits_converge_in_both_delivery_orders

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-035 · Minor · Skip branches that cannot reach the requested ancestor

crates/grimoire-brain/src/graph/taxonomy/cycle.rs:147 — collect_paths

Failure case — A lookup through 20 chained diamonds to an unrelated type follows over a million paths before returning an empty result. collect_paths checks only whether the current path repeats a node. Compute the nodes that can reach the target using the child index, then skip any parent outside that set. This preserves both routes in a reachable diamond and avoids enumerating dead ends.

First regression — crates/grimoire-brain/src/graph/taxonomy/cycle.rs · rc36_cr250_035 — Skip branches that cannot reach the requested ancestor. Exercise a lookup through 20 chained diamonds to an unrelated type follows over a million paths before returning an empty result.

Change — Skip branches that cannot reach the requested ancestor. Compute the nodes that can reach the target using the child index, then skip any parent outside that set.

## Boundaries and checks

Compare reachable diamonds, cycles, disconnected chains and incremental replay to the existing result. Count expansions on dead branches.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

