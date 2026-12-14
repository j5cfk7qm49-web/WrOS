# Round 113 report: Brain PR #250 Major findings (edges, fields, queries, projection)

Branch `neon/brain-majors-r113`, cut from `sprint/brain-outliner` at `cd49943`. No PR opened, nothing merged, no force-push.
"Failed first" means the new test was copied into a clean `cd49943` worktree and failed there; the output is in `logs/base-*.log`.

| Comment | Verdict | Test (failed first?) | Reply for the review thread |
|---|---|---|---|
| 4906653549 | fixed | `graph_edges_r113::a_redo_filtered_to_one_edge_restores_only_that_edge` (yes) | Only an unfiltered Redo now cancels the earlier Undo as a whole; a Redo filtered to one edge inverts just that edge's effects, so the other parallel edge stays removed. |
| 4906653556 | fixed | `graph_edges_r113::undoing_a_partial_resolution_keeps_the_untouched_alternative` (yes) | Undo now supersedes only the target's own version when it restores the displaced value, so alternatives the target never changed stay and the conflict remains visible. |
| 4906658475 | fixed | `graph_fields_r113::concurrent_v1_field_definitions_stay_a_visible_conflict_after_the_lift` (yes) | The lift now turns every v1 FieldSpec version into its own definition and binding at its original origin, and keeps the old fallback for built-in fields with no versions. |
| 4906658479 | fixed | `graph_fields_r113::a_schema_edit_builds_on_the_definition_its_writer_observed` (yes) | Schema edits now copy the newest definition their writer observed (rebuilt from an in-memory definition history during replay), so a concurrent Text redefinition stays a separate alternative without the added choice; no command or saved format changed. |
| 4906658489 | fixed | `graph_fields_r113::an_entry_id_from_another_item_or_field_is_rejected` (yes) | `set_checked_value` now rejects an entry ID whose stored or embedded (item, field) pair differs, with the new `WriteRejection::EntryMismatch`, before validating or writing. |
| 4906658493 | fixed | `graph_fields_r113::retired_types_do_not_satisfy_link_restrictions` (yes) | Both link checks now require the matching type to be live, so a target typed only with a retired type is rejected while a live allowed type still passes. |
| 4906658511 | plan only | none | Bounding this step means making domain replay and fact emission resumable; that crosses into item replay, which round 112 owns, so the plan is in this report instead of a patch. |
| 4906658555 | fixed | `graph_projection_r113::agreed_value_deletes_seek_by_field_and_item` (yes) | Added the `(field_key, item_key)` index on `graph_agreed_values`; the delete now seeks on both columns, and the existing key stays for value lookups. |
| 4906663220 | plan only | none | Keeping withheld extensions out of inheritance needs admission projected separately from lifecycle, which changes the shared `FactChange`/assignment cache contract, so the plan is in this report. |
| 4906663229 | fixed | `graph_rebuild_r113::a_failed_directory_sync_after_the_active_rename_keeps_the_named_generation` (yes, with a test-only fault hook) | If the directory sync fails after `ACTIVE` was replaced, activation now keeps the generation `ACTIVE` names and tracks it, so a reopened manager can still open the cache. |
| 4906663252 | fixed | `graph_query_r113::sqlite_r113::duplicate_rule_rows_do_not_hide_distinct_rows_under_the_candidate_limit` (yes) | Non-recursive stages use `SELECT DISTINCT`, and fixed-point seed and delta steps exclude rows already staged before `LIMIT`, so duplicates can no longer use up the bound. |
| 4906663258 | partly fixed | `graph_query_r113::recursive_reference_joins_charge_intermediate_bindings_to_scratch` (yes) | The recursive reference evaluator now charges every retained join binding against the scratch budget; the simple reference path still joins before paging, and its plan is in this report. |
| 4906663267 | fixed | `graph_query_r113::a_final_anti_join_that_outlives_the_deadline_is_not_complete` (yes) | Deadline and cancel are now checked inside the anti-join and comparison scans and once more before Complete is returned. |
| 4906663292 | fixed | `graph_query_r113::a_superseded_requests_error_is_not_returned_for_the_active_request` (yes) | Every worker message now carries its request ID and revision, and the coordinator drops any message, error or success, that is not for the active request. |
| 4906663301 | fixed | `graph_query_r113::simple_reference_rules_coerce_parent_values_to_items` and `sqlite_r113::simple_sqlite_rules_coerce_parent_values_to_items` (yes, both) | Simple SQL and the simple reference evaluator now fit rule cells to the rule's signature like the staged compiler: note parents become items, root is dropped from Item columns, and items become parents in Parent columns. |
| 4906663306 | fixed | `graph_query_r113::link_comparisons_use_the_same_order_as_sorting_in_the_reference_engine` and `sqlite_r113::link_comparisons_agree_between_sqlite_and_reference` (yes, both) | The review text was cut off after "If a field links to a note, `?v"; the bug it points at is real: the reference engines compared links by `NodeId` order while SQLite and sorting use the external ID, so both reference evaluators now compare non-number values by their text form, as SQLite does. |
| 4906675950 | fixed | `graph_rebuild_r113::checkpointed_saves_during_a_rebuild_are_caught_up` (yes) | The catch-up check now treats any journal advance as catch-up work, including saves already folded into a checkpoint, and re-pins when the update files are no longer contiguous. |
| 4906675955 | fixed | `graph_rebuild_r113::a_save_between_the_catch_up_check_and_activation_is_not_reported_current` (yes) | Activation now rescans the journal while holding the shared publish lock; a late save triggers another catch-up round, or the cache activates as Updating when no rounds remain. |

## Files touched

In the round's file set:
- `src/graph/edges/replay.rs`
- `src/graph/fields/store.rs`, `src/graph/fields/validate.rs`
- `src/graph/projection/sqlite.rs`, `src/graph/projection/rebuild.rs`, `src/graph/projection/rebuild/generations.rs`, `src/graph/projection/rebuild/journal.rs`
- `src/graph/query/rules.rs`, `src/graph/query/runner.rs`, `src/graph/query/sql.rs`
- New tests: `tests/graph_edges_r113.rs`, `tests/graph_fields_r113.rs`, `tests/graph_projection_r113.rs` (runtime only), `tests/graph_query_r113.rs`, `tests/graph_rebuild_r113.rs`

Outside the file set (one visibility change, flagged on purpose):
- `src/model/legacy.rs`: `fn field_definition` became `pub(crate) fn field_definition` so the fields lift can build a definition per v1 version with the same converter. Body unchanged; rustfmt wrapped the signature.

Nothing touched in the lock, sign-in, installer, updater, `os/scripts/*`, `flake.lock`, CI workflows, `Cargo.lock`, the v1 format or the envelope.

## Notes for the integrator

- New public items: `RebuildConfig::fail_activation_manifest_sync` (test fault hook, default `false`), `WriteRejection::EntryMismatch(EntryId)`, `runner::Completion { request_id, revision, result }`. `QueryCoordinator::filter_completion` now takes a `Completion` instead of a bare result.
- New cache index `graph_agreed_values_item ON graph_agreed_values (field_key, item_key)`, created with `IF NOT EXISTS`, so existing caches gain it on open. No cache schema bump.
- `FieldStore` has a new in-memory `definition_history`, rebuilt by replay and never saved. `FieldStore` equality now includes it.
- Reference value comparisons for every kind except numbers now use `encode_value_text_rep`. That is the order SQLite already used and the order results are sorted in. Text, URL and date comparisons are unchanged in practice; link, choice and file-hash comparisons change in the reference engines only.
- Edge undo now supersedes only the target's version for every register (from, to, kind, details), not only details.
- The recursive reference evaluator now returns `LimitReached(ScratchSpace)` when retained join bindings exceed the remaining scratch budget (default 16 MiB, at about 64 + 48 bytes per bound variable per binding).
- Rounds 112 and 114 run in parallel. I changed nothing under `graph/items`, `bounded_store/*`, `loro_store/*`, `graph/bundle`, `graph/markdown` or `graph/study`.

## Plans for the findings not fully fixed

### 4906663220: withheld type extensions in projected inheritance

The cause: `collect_fact_changes` emits every live assignment, and both `ReferenceProjection::effective_type_set` and the SQLite effective-type query follow every live `TypeExtension`. They do not know that taxonomy replay withheld one side of a cycle.

1. Add an `admitted: bool` to what the projection stores for a type-extension assignment. Either add a field next to `Assignment` in `FactChange::Assignment`, or add a separate `FactChange::WithheldExtension(RelationId)`. This is the shared contract change that put this finding at "plan only".
2. In `rebuild/facts.rs`, mark a live extension admitted only when `taxonomy.direct_type_parents(child)` contains `parent`. Keep emitting the withheld assignment so conflict inspection can still read it.
3. SQLite: add an `admitted` column to `graph_assignments` (default 1) and bump the cache schema so old caches rebuild. In the effective-type query, filter on `live = 1 AND (kind <> extension OR admitted = 1)`. Reference: the same filter in `effective_type_set`.
4. Test: the `graph_taxonomy.rs:549-587` cycle where `B → A` wins. An item typed `A` must have effective types `{A}` only in both projections, and `type_cycle_conflicts` must still list `A → B`.

### 4906658511: bounding the domain replay step

`ReplayingDomains` calls `replay_domains(&history)` and then `collect_fact_changes`. Each runs over the whole history and the whole state in one `step()`.

1. Split the state into sub-steps: validate history; replay items; replay edges; replay taxonomy; replay fields, library and study. Each sub-step returns to the driver. Cancellation and `batch_size` are checked between them.
2. Make each domain replay resumable with an op cursor (`next_op_index`). Edges already have an incremental `insert`/`apply` path. Taxonomy and fields can take the same shape (`apply_command` per op). Item replay belongs to round 112, so its cursor API has to land there first.
3. Turn `collect_fact_changes` into a `FactCursor` that yields facts in the same order: items, placements, edges, taxonomy, fields, then the rest. It keeps a per-section position, so `StagingFacts` pulls `batch_size` facts at a time instead of building one `Vec`.
4. Report `units_processed` as the ops replayed or facts emitted in that step.
5. Test: with `batch_size = 1` on a library of a few hundred notes, `ReplayingDomains` must take several steps, each must process at most a bounded number of ops, and `cancel()` between steps must stop it before facts are staged.

### 4906663258: the simple reference path (the part not fixed)

`eval_reference` (`sql.rs`) builds the full join in `eval_body` before paging, and it gets no budget.

1. Give `eval_advanced_reference` and `eval_body` a `max_bindings` (or byte budget) argument, and return an `Exceeded` result that the runner maps to `LimitReached(ScratchSpace)`. Passing the runner's `scratch_budget_bytes` through `run_reference_query` is enough.
2. Or route `ExecutionKind::Simple` advanced queries through `eval_recursive_reference`. That evaluator already handles non-recursive strata and now charges bindings, deadline and cancel. It is less code, but it changes which evaluator the simple conformance tests compare against.
3. Test: the cross join in `recursive_reference_joins_charge_intermediate_bindings_to_scratch`, without the recursive rule, must also end as `ScratchSpace`.

## Checks (all on this branch, toolchain 1.100.1)

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`: clean (`logs/clippy.log`). With `--features runtime`: clean (`logs/clippy-runtime.log`). `eval_body_bounded` took one more argument, so it carries the repo's existing `#[allow(clippy::too_many_arguments)]`.
- `cargo test -p grimoire-brain --locked`: 151 passed, 0 failed, 1 ignored (`logs/test.log`).
- `cargo test -p grimoire-brain --locked --features runtime`: 227 passed, 0 failed, 2 ignored (`logs/test-runtime.log`).
- `python3 -I tools/check-wros.py`: PASS (`logs/check-wros.log`). Its release-gate line about notice files is unchanged from base.
- Failing-first output on base `cd49943`: `logs/base-graph_edges_r113.log`, `logs/base-graph_fields_r113.log`, `logs/base-graph_projection_r113.log`, `logs/base-graph_query_r113.log`, `logs/base-graph_query_r113-runtime.log`, `logs/base-graph_rebuild_r113.log`. On base, `EntryMismatch` does not exist, so the fields test was given a sed edit for that run only, recorded in the log. The generation sync test needs a fault hook that base lacks; `logs/base-injection-hook.patch` is the hook alone, applied to base for that run.
