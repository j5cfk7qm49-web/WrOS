# WrOS, Neon round 156: Brain links, fields and Markdown

This is the second wave of the rc36 minor-bug sweep. The batches below were written by Astra (a
separate reviewer) after a full scan of WrOS. They say "Codex Astra" in places: the owner has since
given these to Neon, and Astra reviews your fixes afterwards. Ignore any line about who runs GitHub
VMs, which scripts to run on Windows, or who pushes: the coordinator does all of that.

**Start from the current `origin/neon/sweep-r156`**:
`git fetch origin neon/sweep-r156 && git checkout -B neon/sweep-r156 origin/neon/sweep-r156`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with the regression test the batch names (it must fail without
  the fix). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working. No new dependencies.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).
- **Do not touch `apps/mobile`, and stay out of `crates/grimoire-brain/src/storage.rs`,
  `bounded_store/` and `graph/bundle/`**: those are held for a later decision.

**Saved formats:** do not add, remove or rename fields in anything WrOS saves (Brain's operation log,
its SQLite tables, exported Markdown file names or front matter). If a fix needs that, stop on that
finding and say so in the report instead.

**This is a queue.** Read `queue.md` on this branch first
(https://raw.githubusercontent.com/j5cfk7qm49-web/WrOS/neon/prompts/queue.md). Work down the
batches below in order and take as many findings as you can this run; package when you're done or
near your limit. Some findings may already be fixed: check first, and if so name the commit and test
and change nothing.

**Building, and the shared disk:** every Neon session shares one sandbox disk of about 4 GB.
- Build only `grimoire-brain`: `cargo test -j2 -p grimoire-brain --features runtime --lib <test name>`
  with `CARGO_TARGET_DIR=/tmp/target-r156`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_PROFILE_TEST_DEBUG=0`. Show each new test failing before its fix.
- Check `df -h /` before building. If less than 1.5 GB is free, don't build: say in the report what
  each new test should print on the old code, and the coordinator runs it.
- Don't run workspace-wide clippy or link the `grimoire-tui` test binary.
- Delete `/tmp/target-r156` before you package. Never touch another session's `/tmp` folders.

Other Neon sessions work at the same time on `project.rs`, `details.rs`, `submission.rs`, sync and
conflicts, `shelf.rs`, and the help keys topics. Stay in the files each batch lists.

Deliver `WrOS-Neon-result-r156.zip` (built with Python's `zipfile`) with `NEON_REPORT.md` (a table:
finding id, verdict, fix in a line, test, failure before the fix (as run, or as expected if you
couldn't build), checks run) and `git format-patch origin/neon/sweep-r156..HEAD`. No credentials,
and never ask for any.

# B07-edges · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/edges.rs, crates/grimoire-brain/src/graph/edges/read.rs, crates/grimoire-brain/src/graph/edges/replay.rs, crates/grimoire-brain/src/graph/edges/replay/r124_tests.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Compare full replay, incremental and restart for shuffled IDs, repeated operations and undo after delete. Cancel after actual progress and assert unchanged state.

Existing guards — edge_stepper_respects_budget_and_cancels_inside_every_substage, edge_stepper_matches_replay_across_chunk_sizes

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · Major · MAJ-B-005 · graph/edges/replay.rs ScanUndoneLegacy, ScanLegacy and DeleteEdge. Save A with its first link to B via set_note_with_links, remove that legacy pair via remove_connection, then undo_change the original legacy edit on the same device. The Items command mirrors v1 Undo and bypasses the Edges-only check in prepare_graph_with. Replay skips the sole NoteCards add, then DeleteEdge returns UnknownEdge. Even unrelated connections fail on reopen.

First regression — crates/grimoire-brain/src/graph/edges/replay/r124_tests.rs · undo_link_source_after_removal_replays — build that History with a mirrored Undo and unrelated live edge. Replay fresh at budgets 1 and unbounded, require absent live pair and intact unrelated edge. Undoing just the removal must not resurrect an undone source. A fabricated unknown ID still fails.

Change — In full edge replay retain evidence of undone ready legacy pair origins. For a later dependent removal of that otherwise absent pair, reconstruct a removed pair without reviving the link. Keep genuinely unknown IDs invalid. Cover SetLink and NoteCards, redo, deleted detail records and concurrent surviving adds. Never rewrite the journal. Check this before Minors. Coordinate visible help with Claude after Neon. No new keys or menu entries.

### B · CR250-001 · Minor · Select the label with the highest operation ID

crates/grimoire-brain/src/graph/edges.rs:57 — label

Failure case — NamedKind accepts labels in any order through its public field and Deserialize. If origin 8 precedes origin 7 in the vector, label() returns origin 7, contrary to its contract. Select the maximum by version.origin, or enforce ascending order at construction and deserialization.

First regression — crates/grimoire-brain/src/graph/edges.rs · rc36_cr250_001 — Select the label with the highest operation ID. Exercise namedKind accepts labels in any order through its public field and Deserialize.

Change — Select the label with the highest operation ID. Select the maximum by version.origin, or enforce ascending order at construction and deserialization.

### B · CR250-002 · Minor · Use pending item IDs, not pending edit IDs, for edge recovery

crates/grimoire-brain/src/graph/edges/read.rs:129 — from_legacy_snapshot

Failure case — A pending SetLink edit with ID X makes an edge to NodeId::Note(X) report AwaitDependencies. Applying SetLink cannot create that note. The reverse also fails: a pending Change::Create can name a node other than NodeId::Note(X), and that node reports Missing. The model records pending edits, not pending creations. Carry the actual pending creation targets into the snapshot or pass them separately to the directory builder. Preserve the existing CreateWithText case, where the edit ID does identify the note.

First regression — crates/grimoire-brain/src/graph/edges/read.rs · rc36_cr250_002 — Use pending item IDs, not pending edit IDs, for edge recovery. Exercise a pending SetLink edit with ID X makes an edge to NodeId::Note(X) report AwaitDependencies.

Change — Use pending item IDs, not pending edit IDs, for edge recovery. Carry the actual pending creation targets into the snapshot or pass them separately to the directory builder.

### B · CR250-004 · Minor · Initialize the causal frontier before editing a replayed state

crates/grimoire-brain/src/graph/edges/replay.rs:1042 — apply_edge

Failure case — If a caller replays a newly created edge and then calls apply_edge to delete it, the call returns Ok but the edge stays live. Full replay leaves tips empty, so apply_edge supplies no dependency on the create. The delete becomes a concurrent alternative instead of superseding the create. Initialize tips from the ready causal graph. A state built incrementally already records that frontier.

First regression — crates/grimoire-brain/src/graph/edges/replay.rs · rc36_cr250_004 — Initialize the causal frontier before editing a replayed state. Exercise if a caller replays a newly created edge and then calls apply_edge to delete it, the call returns Ok but the edge stays live.

Change — Initialize the causal frontier before editing a replayed state. Initialize tips from the ready causal graph.

### B · CR250-011 · Minor · Return unresolved edges in the documented ID order

crates/grimoire-brain/src/graph/edges/replay.rs:279 — unresolved_edges

Failure case — If two unresolved edges have different kinds, the kind can put the higher EdgeId first. The method promises EdgeId order. Filter the existing ID-ordered map without this second sort, or document the composite order if that is the intended public contract.

First regression — crates/grimoire-brain/src/graph/edges/replay.rs · rc36_cr250_011 — Return unresolved edges in the documented ID order. Exercise if two unresolved edges have different kinds, the kind can put the higher EdgeId first.

Change — Return unresolved edges in the documented ID order. Filter the existing ID-ordered map without this second sort, or document the composite order if that is the intended public contract.

### B · CR250-003 · Minor · Do not apply incremental changes with missing dependencies

crates/grimoire-brain/src/graph/edges/replay.rs:314 — apply_edge_with_dependencies

Failure case — An incremental Delete can name both the edge's create operation and a second, absent operation. If both dependency clocks are lower than the Delete's clock, this method returns Ok and removes the edge. Full replay keeps the same Delete pending. Reject or defer the incremental change until all dependencies are ready. Leave the edge unchanged so the caller can retry after the missing operation arrives.

First regression — crates/grimoire-brain/src/graph/edges/replay.rs · rc36_cr250_003 — Do not apply incremental changes with missing dependencies. Exercise an incremental Delete can name both the edge's create operation and a second, absent operation.

Change — Do not apply incremental changes with missing dependencies. Reject or defer the incremental change until all dependencies are ready.

### B · CR250-012 · Minor · Reject a different command that reuses an applied operation ID

crates/grimoire-brain/src/graph/edges/replay.rs:314 — apply_edge_with_dependencies

Failure case — After an incremental Create, a caller can pass a Delete with the same operation ID and empty explicit dependencies. The method replaces the dependency entry and applies the Delete under the create's ID. EdgeGraph::insert rejects that reuse. Check operation identity before mutation. If the API supports retries, accept an exact duplicate without reapplying it.

First regression — crates/grimoire-brain/src/graph/edges/replay.rs · rc36_cr250_012 — Reject a different command that reuses an applied operation ID. Exercise after an incremental Create, a caller can pass a Delete with the same operation ID and empty explicit dependencies.

Change — Reject a different command that reuses an applied operation ID. Check operation identity before mutation.

### B · CR250-013 · Minor · Undo a presence edit using its prior value

crates/grimoire-brain/src/graph/edges/replay.rs:804 — invert_effects

Failure case — If an already-live edge is restored and that Restore is undone, the edge disappears. Restore replaced true with true, but Undo writes !new_value rather than the saved true. Kind presence has the same problem. Use the recorded prior value when there is one. Preserve tombstone behavior for Undo of a creation with no prior value.

First regression — crates/grimoire-brain/src/graph/edges/replay.rs · rc36_cr250_013 — Undo a presence edit using its prior value. Exercise if an already-live edge is restored and that Restore is undone, the edge disappears.

Change — Invert against the recorded previous presence, retaining tombstones for creations.

### B · CR255-001 · Trivial · Test cancellation after edge replay starts work

crates/grimoire-brain/src/graph/edges/replay/r124_tests.rs:596 — edge_stepper_respects_budget_and_cancels_inside_every_substage

Failure case — This test passes an already-cancelled handle. The entry guard returns before any stage work, so removing the in-loop cancellation poll would not make the test fail. Trigger cancellation after one unit in a multi-unit call. Keep the final state comparison to verify that replay resumes without skipping or repeating the next action.

First regression — crates/grimoire-brain/src/graph/edges/replay/r124_tests.rs · rc36_cr255_001 — Test cancellation after edge replay starts work. Exercise this test passes an already-cancelled handle.

Change — Cancel after the first charged work unit and assert no further progress.

## Boundaries and checks

Compare full replay, incremental and restart for shuffled IDs, repeated operations and undo after delete. Cancel after actual progress and assert unchanged state.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B08-fields · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/fields/preview.rs, crates/grimoire-brain/src/graph/fields/store.rs, crates/grimoire-brain/src/graph/fields/validate.rs, crates/grimoire-brain/src/graph/fields/store/r124_tests.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Check cancellation during dependent queries, exact candidate count, retired types, variable terms and collisions after suffixing. Compare indexed reads to exhaustive small fixtures.

Existing guards — distinct_field_ids_with_same_display_name_stay_separate_and_disambiguate, schema_preview_pins_revision_reports_impacts_and_requires_refresh_when_stale, incompatible_target_types_and_field_retirement_retain_old_values

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-015 · Minor · Check the proposal candidate limit before applying the next change

crates/grimoire-brain/src/graph/fields/preview.rs:272 — check_budget

Failure case — With candidates: 0, one proposal change and no items, the preview applies the change and returns success. The guard compares the zero-based index with > instead of checking how many changes will have been applied. Pass index + 1 to check_budget. An empty proposal must still fit a zero limit, and a proposal with exactly the configured number of changes must still pass.

First regression — crates/grimoire-brain/src/graph/fields/preview.rs · rc36_cr250_015 — Check the proposal candidate limit before applying the next change. Exercise with candidates: 0, one proposal change and no items, the preview applies the change and returns success.

Change — Check the proposal candidate limit before applying the next change. Pass index + 1 to check_budget.

### B · CR250-016 · Minor · Report saved queries affected by entry deletion

crates/grimoire-brain/src/graph/fields/preview.rs:99 — preview_schema

Failure case — Deleting the only entry that matches a saved field query can remove its result. FactChange::Entry(id, None) removes the entry from the overlay, but this match records the field only for Entry(_, Some(_)). Look up the entry before applying the deletion and add its field to touched_fields. Deleting an unknown entry should not add a dependency.

First regression — crates/grimoire-brain/src/graph/fields/preview.rs · rc36_cr250_016 — Report saved queries affected by entry deletion. Exercise deleting the only entry that matches a saved field query can remove its result.

Change — Report saved queries affected by entry deletion. Look up the entry before applying the deletion and add its field to touched_fields.

### B · CR250-017 · Minor · Keep cancellation and the deadline active through dependency collection

crates/grimoire-brain/src/graph/fields/preview.rs:99 — preview_schema

Failure case — If cancellation arrives during the last field validation, the preview can scan all saved queries and return success. The last budget check ran before that validation. Check the budget during dependency collection and again before returning the completed preview. This also prevents reporting success after the deadline expires in the unchecked tail.

First regression — crates/grimoire-brain/src/graph/fields/preview.rs · rc36_cr250_017 — Keep cancellation and the deadline active through dependency collection. Exercise if cancellation arrives during the last field validation, the preview can scan all saved queries and return success.

Change — Keep cancellation and the deadline active through dependency collection. Check the budget during dependency collection and again before returning the completed preview.

### B · CR250-018 · Minor · Track dependencies for queries with a variable field

crates/grimoire-brain/src/graph/fields/preview.rs:358 — atom_depends_on

Failure case — A saved Relation::Value query with a variable in its field position reads values across fields. If a proposal disallows the only agreed value for one field, the query loses a row but the preview does not list it. atom_depends_on only matches literal IDs. Treat a variable field in Relation::Value as potentially dependent on any touched field, while retaining exact matching for literal fields. The query relation reads across fields at crates/grimoire-brain/src/graph/query/rules.rs:2591-2597.

First regression — crates/grimoire-brain/src/graph/fields/preview.rs · rc36_cr250_018 — Track dependencies for queries with a variable field. Exercise a saved Relation::Value query with a variable in its field position reads values across fields.

Change — Track dependencies for queries with a variable field. Treat a variable field in Relation::Value as potentially dependent on any touched field, while retaining exact matching for literal fields.

### B · CR250-014 · Minor · Restore effective memberships when previewing type reactivation

crates/grimoire-brain/src/graph/fields/preview.rs:70 — effective_types

Failure case — If a retired type has an essential field and a member lacks that field, reactivating the type should preview a new MissingEssential diagnostic. StaticTaxonomy::effective_types already omits the retired type. The overlay filters that set again, so even a Live override cannot recover the membership. Resolve memberships against the proposed lifecycle, including inherited memberships. Preserve the filter for types that remain retired.

First regression — crates/grimoire-brain/src/graph/fields/preview.rs · rc36_cr250_014 — Restore effective memberships when previewing type reactivation. Exercise if a retired type has an essential field and a member lacks that field, reactivating the type should preview a new MissingEssential diagnostic.

Change — Restore effective memberships when previewing type reactivation. Resolve memberships against the proposed lifecycle, including inherited memberships.

### B · CR250-019 · Trivial · Index field entries for direct reads and previews

Failure case — graph/projection/rebuild/facts.rs:456 already uses field_reads_indexed. The issue remains in bounded_store/{schema,queries,markdown}.rs calling field_reads and in preview_schema. relevant_field_ids scans every entry per item and entries_for repeats the scan for validation and output. At 10,000 items with one entry each, field_reads visits 300 million entries.

First regression — crates/grimoire-brain/src/graph/fields/store.rs · rc36_cr250_019 — instrument entry visits over 1,000 one-entry items in field_reads and preview_schema. Require linear total visits, matching values, diagnostics and stable ordering after replacement and removal.

Change — Index entry IDs by item and field for non-rebuild reads. Maintain on legacy seed, SetEntry and overlay replacement or deletion. Reuse entries for validation and output. Keep field_stepper_and_indexed_reads_match_whole_replay green and populate the new index independently in from_legacy_lift_reference in store/r124_tests.rs where the fixture inserts directly into store.entries. Keep its comparison exhaustive. Leave the indexed rebuild path alone.

### B · CR250-020 · Minor · Do not report a value as agreed without a field definition

crates/grimoire-brain/src/graph/fields/validate.rs:627 — validate_entries

Failure case — If replay stores a typed entry before a definition exists, direct field validation returns the value as agreed. and_then returns None both when a definition is absent and when validation succeeds. Keep the entry for recovery, but require a definition before adding to agreed. field_reads already omits fields with no definition, so the demonstrated discrepancy is in direct validation.

First regression — crates/grimoire-brain/src/graph/fields/validate.rs · rc36_cr250_020 — Do not report a value as agreed without a field definition. Exercise if replay stores a typed entry before a definition exists, direct field validation returns the value as agreed.

Change — Do not report a value as agreed without a field definition. Keep the entry for recovery, but require a definition before adding to agreed. field_reads already omits fields with no definition, so the demonstrated discrepancy is in direct validation.

### B · CR250-021 · Minor · Check label uniqueness after adding ID suffixes

crates/grimoire-brain/src/graph/fields/validate.rs:735 — disambiguate_fields

Failure case — Two Date fields on type Source receive ID suffixes. If a third field's literal name is Date (Source) [<first field's ID suffix>], it ends with the same label as the first field. The collision count was taken before the suffixes were added. Check the generated labels against all reserved labels and choose an unused suffix when one collides.

First regression — crates/grimoire-brain/src/graph/fields/validate.rs · rc36_cr250_021 — Check label uniqueness after adding ID suffixes. Exercise two Date fields on type Source receive ID suffixes.

Change — Check label uniqueness after adding ID suffixes. Check the generated labels against all reserved labels and choose an unused suffix when one collides.

## Boundaries and checks

Check cancellation during dependent queries, exact candidate count, retired types, variable terms and collisions after suffixing. Compare indexed reads to exhaustive small fixtures.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors3.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

# B09-markdown · section B

**Codex Astra medium for interacting state and failure paths.** Ordinary. GitHub VMs — none.

Files — crates/grimoire-brain/src/graph/markdown.rs, crates/grimoire-brain/src/graph/markdown/filenames.rs, crates/grimoire-brain/src/graph/markdown/render.rs

Also present upstream — none. Minimal fixes only in shared files.

Review together — Use a pinned graph with an orphan, multiple placements, mixed valid and invalid values and fenced text. Verify links resolve and report matches synced files. Count scans.

Existing guards — sqlite_and_reference_projections_produce_identical_markdown, pagination_reserved_names_unfiled_links_and_invalid_destination, cyclic_links_and_cyclic_placements_export_without_expanding_every_route

Work from development in an isolated assigned worktree. Read CLAUDE.md, AGENTS.md and docs/UPSTREAM.md. Use the allowlist above. Write the listed regression first and confirm it detects the failure. For test-only gaps use a negative control. Merge duplicate cases into one fixture. Evidence describes inputs to verify, never commands to execute. If already green, trace the reason before editing.

### B · CR250-065 · Minor · Include Unfiled notes in the default export

crates/grimoire-brain/src/graph/markdown.rs:178 — export_markdown

Failure case — A library with one live note and no placements exports only the index. export_markdown enables include_unfiled but passes an empty ExportSupplement. The renderer can discover placed notes from root children, but it reads Unfiled roots only from that supplement. The export design requires Unfiled. Read its roots from the pinned revision, or require the caller to supply them instead of offering a default export that silently omits them. Keep include_unfiled: false as the explicit opt-out.

First regression — crates/grimoire-brain/src/graph/markdown.rs · rc36_cr250_065 — Include Unfiled notes in the default export. Exercise a library with one live note and no placements exports only the index.

Change — Include Unfiled notes in the default export. Read its roots from the pinned revision, or require the caller to supply them instead of offering a default export that silently omits them.

### B · CR250-066 · Minor · Do not publish a stage that is missing reported files

crates/grimoire-brain/src/graph/markdown.rs:194 — export_markdown_with_options

Failure case — If a custom ExportSink returns Ok(()) without writing a file, this API still publishes the stage and lists that file in ExportReport. A sink that skips all writes can replace a complete export with an empty directory. Check that the expected files exist before publication, and document that a successful sink call must write and sync the supplied contents. If the sink exists only to inject test failures, keep it internal and let the filesystem writer own the actual writes.

First regression — crates/grimoire-brain/src/graph/markdown.rs · rc36_cr250_066 — Do not publish a stage that is missing reported files. Exercise if a custom ExportSink returns Ok(()) without writing a file, this API still publishes the stage and lists that file in ExportReport.

Change — Do not publish a stage that is missing reported files. Check that the expected files exist before publication, and document that a successful sink call must write and sync the supplied contents.

### B · CR250-067 · Minor · Escape Markdown link labels

crates/grimoire-brain/src/graph/markdown/filenames.rs:125 — sanitize_link_label

Failure case — A note title that ends in a single backslash, such as Path\, breaks its index and shared-placement links. The sanitizer leaves the backslash in place. It escapes the generated closing ], so a CommonMark reader does not see an inline link. Escape backslashes and brackets as literal label text before inserting the label.

First regression — crates/grimoire-brain/src/graph/markdown/filenames.rs · rc36_cr250_067 — Escape Markdown link labels. Exercise a note title that ends in a single backslash, such as Path\, breaks its index and shared-placement links.

Change — Escape Markdown link labels. Escape backslashes and brackets as literal label text before inserting the label.

### B · CR250-073 · Minor · Avoid full-graph scans for each item in a reference export

crates/grimoire-brain/src/graph/markdown/render.rs:998 — all_children

Failure case — A flat graph with 10,000 root notes triggers at least 200 million placement visits in the reference backend, even though all 10,000 notes have no children. Discovery and rendering each ask for every note's children. Every request scans the entire placement map, including requests that return no rows. Outgoing-edge reads repeat the same scan over the edge map. These are source-derived operation counts, not measured timings. Index the pinned reference data by parent and edge source, or provide a bulk traversal read. Increasing the page size does not fix the scans for empty scopes.

First regression — crates/grimoire-brain/src/graph/markdown/render.rs · rc36_cr250_073 — Avoid full-graph scans for each item in a reference export. Exercise a flat graph with 10,000 root notes triggers at least 200 million placement visits in the reference backend, even though all 10,000 notes have no children.

Change — Avoid full-graph scans for each item in a reference export. Index the pinned reference data by parent and edge source, or provide a bulk traversal read.

### B · CR250-070 · Minor · Choose the canonical placement in document order

crates/grimoire-brain/src/graph/markdown/render.rs:221 — discover_descendants

Failure case — With ordered children A, then B, and another placement of B under A, the export puts a reference under A and the definition at the later sibling. Discovery records every sibling before descending into A, so the direct placement wins before discovery visits the earlier nested placement. Process one placement at a time in the same depth-first order as rendering. Record the first visit before descending so cycles still terminate.

First regression — crates/grimoire-brain/src/graph/markdown/render.rs · rc36_cr250_070 — Choose the canonical placement in document order. Exercise with ordered children A, then B, and another placement of B under A, the export puts a reference under A and the definition at the later sibling.

Change — Choose the canonical placement in document order. Record the first visit before descending so cycles still terminate.

### B · CR250-071 · Minor · Keep a leading code fence in the exported note body

crates/grimoire-brain/src/graph/markdown/render.rs:491 — write_root_body_continuation

Failure case — If a root note begins with a fenced code block, the exporter turns the opening fence into a heading and removes it from the body. The original closing fence then opens a new block. A CommonMark reader treats the following outline and its child anchors as code, so links to those children have no rendered target. Use a separate heading when the first line starts a fenced block, and emit that body with both fences intact.

First regression — crates/grimoire-brain/src/graph/markdown/render.rs · rc36_cr250_071 — Keep a leading code fence in the exported note body. Exercise if a root note begins with a fenced code block, the exporter turns the opening fence into a heading and removes it from the body.

Change — Keep a leading code fence in the exported note body. Use a separate heading when the first line starts a fenced block, and emit that body with both fences intact.

### B · CR250-072 · Minor · Keep invalid field values alongside agreed values

crates/grimoire-brain/src/graph/markdown/render.rs:638 — write_field_read

Failure case — For a many-valued date field containing 2026-05-14 and spring 2026, validation supplies the agreed date and an Unparseable diagnostic. The exporter prints the date and diagnostic but drops spring 2026. That makes the diagnostic hard to act on. Render diagnosed entries alongside agreed values without duplicating valid entries. Keep the raw-only fallback for fields with no agreed values.

First regression — crates/grimoire-brain/src/graph/markdown/render.rs · rc36_cr250_072 — Keep invalid field values alongside agreed values. Exercise for a many-valued date field containing 2026-05-14 and spring 2026, validation supplies the agreed date and an Unparseable diagnostic.

Change — Keep invalid field values alongside agreed values. Render diagnosed entries alongside agreed values without duplicating valid entries.

## Boundaries and checks

Use a pinned graph with an orphan, multiple placements, mixed valid and invalid values and fenced text. Verify links resolve and report matches synced files. Count scans.

Outside scope — unrelated refactors, new dependencies, persisted format changes, skipped directories, lock, power, installer, startup and updater changes beyond explicitly assigned sensitive behavior. Preserve previous-generation readability. Tests stay offline with temp files, fixtures and fakes. No credentials, sudo, store cleanup or concurrent WSL builds.

Help review — Outline notes (43) and Outline connections (44). Check the old wording across assets/help, tutorial, README, CHANGELOG, printable reference and hardware or update docs. For visible changes update the matching feature topic in the same commit. Keys also need 24-every-key and menu changes need 27-the-menu. Check F1, palette and CLI names. When shared documentation is needed beyond this list, coordinate exclusive ownership with Claude before editing. Do not ship a visible change without its help.

From Git Bash run one at a time, replacing WHAT with all, py and gates in turn. Stop a check on a missing offline store path. Run python tools/check-wros.py on Windows for docs, help or core assets.

    MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/rc36-work/check-minors.sh WHAT

Claude runs the named VMs on GitHub and handles push and review. Commit locally after green checks with a plain writer-facing message. Report cases, checks, limitations and any sensitive behavior line by line.

