DUET REPORT 11

# Brain's test helpers, file names and tables (the rest of #282)

Draft pull request [#312](https://github.com/j5cfk7qm49-web/WrOS/pull/312). **Merge [#308](https://github.com/j5cfk7qm49-web/WrOS/pull/308) (job 5) first, then this one.** They merge without a conflict in either order. Only `tests/brain/main.rs` is in both.

There are no questions for the owner. What follows is the pull request's description, without its last line.

The rest of #282: one shared module for Brain's test helpers, no test files named after review rounds, and tables for tests that differ only in their values. Tests only, so nothing changes for a writer and the help stays as it is.

**Before:** Brain's integration tests declared `op`, `node`, `note` and similar helpers again in most files. 17 files, and six modules in `src`, were named after the review round that added them (`_r112`, `_r123`), which says nothing about what they test.

**After:** the helpers are in `tests/brain/common.rs`, each of those files is part of the file for its subject, and 26 tests that checked the same things with different values are 8 tests. No value was dropped.

## Every test, before and after

| | `tests/brain/` | the six modules in `src` | Together |
| --- | --- | --- | --- |
| `development` at a17909fa | 321 | 33 | 354 |
| After the first commit | 321 | 33 | **354, with the same names** |
| After the second commit | 304 | 32 | **336** |

Three of the tests in `tests/brain/` are marked `#[ignore]`, before and after, so a run says 318 passed on `development` and 301 here. The other 18 are rows in a table now:

| Tests before | Now | Rows |
| --- | --- | --- |
| `graph_projection`: `reference_passes_…_conformance` for supplied, schema and values, dangling edges, errors and ordering | `reference_passes_conformance` | 4 |
| `graph_projection`: `sqlite_passes_…_conformance`, the same four | `sqlite_passes_conformance` | 4 |
| `graph_query`: `recursive_reference_joins_charge_…`, `simple_reference_joins_charge_…`, `long_text_join_hits_scratch_limit`, `tag_closure_exceeding_…`, `type_closure_exceeding_…`, and `large_text_relation_hits_scratch_limit_…` from `graph_query_tuples_budget` | `a_run_that_needs_more_than_its_scratch_budget_stops_with_the_scratch_limit` | 6 |
| `graph_outline_connections`: `a_query_joins_a_relationship_…`, `a_query_by_type_and_field_…`, `a_text_query_finds_words_…`, `a_placed_query_sees_…` | `a_query_returns_the_matching_note_by_title` | 4 |
| `graph_outline`: `losing_the_view_cache_…`, `a_restart_mid_rebuild_…` | `a_lost_or_half_rebuilt_view_keeps_the_journal_and_reads_the_outline` | 2 |
| `graph_rebuild`: `a_withheld_type_extension_is_not_inherited_after_a_rebuild` and `…_in_the_sqlite_index` | `a_withheld_type_extension_is_not_inherited_after_a_rebuild` | 2 |
| `bounded_study`: `saved_text_search_study_…`, `tag_study_reaches_cards_past_the_first_page` | `filtered_study_reaches_cards_past_the_first_page` | 2 |
| `graph/items/replay`: `item_stepper_bounds_removal_…` and `…_deletion_conflict_collection` | `item_stepper_bounds_conflict_collection` | 2 |

That is 26 tests in 8 tables. `graph_query_tuples_budget.rs` had only one test left, `small_text_relation_still_completes`. It moved to `graph_query.rs` as it was, and the file is gone. A failing row is named in the message. The four queries now all check the title, which two didn't before, and that the result isn't cut short, which three didn't.

## How the first commit went

| File | Tests | Now in |
| --- | --- | --- |
| `graph_bundle_r114` | 7 | `graph_bundle` |
| `graph_edges_r113` | 2 | `graph_edges` |
| `graph_fields_r113`, `_r125` | 4, 3 | `graph_fields` |
| `graph_items_r112`, `_r123` | 4, 4 | `graph_items` |
| `graph_markdown_r114`, `_r128` | 3, 7 | `graph_markdown` |
| `graph_outline_r112` | 6 | `graph_outline` |
| `graph_projection_r113` | 1 | `graph_projection` |
| `graph_publication_r112`, `_r123` | 2, 3 | `graph_publication` |
| `graph_query_r113`, `_r127` | 9, 7 | `graph_query` |
| `graph_rebuild_r113`, `_r124_e2e` | 6, 3 | `graph_rebuild` |
| `graph_study_r114` | 2 | `graph_study` |
| `src/**/r124_tests.rs`, six modules | 33 | `step_tests.rs` in the same place, since they test the step-by-step replays |

- A script compared all 354 tests before and after. In 67 of them the name or the order of arguments of a helper changed, and nothing else did.
- Where a folded file had its own library or device number, it uses the one of the file it joined: in `graph_bundle`, `graph_items`, `graph_markdown` and `graph_rebuild`. The order between devices, which decides who wins, is the same.
- The six modules needed one changed `mod` line each in the file above them (`model.rs`, `publication.rs`, two `replay.rs`, `store.rs`, and `replay.rs` for the taxonomy). They share `op`, `gop` and `CHUNK_SIZES` now.
- `graph/projection/` is as it was, since job 1 (#303 and #304) isn't merged.
- `convergence.rs`, `recovery.rs` and `bounded_store.rs` are untouched, because job 5 changes them.

## Where this meets other pull requests

**Merge #308 (job 5) first, then this one.** Both change `tests/brain/main.rs`: #308 its first comment, this one the list of files. Git merges the two without a conflict in either order. #308 moves tests out of three files that this one leaves alone, and renames the `qualification` feature, which nothing here uses. Merging #308 first is only my preference, since it changes the counts above: eight of the 304 tests move to its new crate, and 296 stay.

I also merged this with #302, #303, #304 and #308 together, without conflicts. With #308's `bench-hooks` feature, clippy is clean on the result and all of Brain's tests pass.

Any open branch that still adds a test to one of the 17 folded files will conflict. None of today's `claude/rc37-*` or `duet/` branches does.

## Checks

| Check | Result |
| --- | --- |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean, and with `--features qualification` for Brain too |
| `cargo test -p grimoire-brain --features qualification --locked` | all pass as a normal user |
| `cargo test --workspace --locked` | 3,487 passed, 25 failed, 14 ignored |

This machine runs `cargo` as root, and those 25 tests need a normal user: most check that a file without permission can't be read or written. I ran the eight test programs with a failure again as a normal user, and every test passed. The three in Brain's unit tests are among them.

The tests also compile without the `runtime` feature, as they did before. No test failed before, since only tests moved.

## What I didn't do

- Tests that look alike but check different things stay apart. Examples are the budget and cancel tests of the four replays, which run different code, and a query that is cancelled, runs out of time or has a mistake.
- Test names that carry a review round (`…_r112`, `r128_…`) keep it, since the list asks for the same tests in the first commit. They could lose it later.
- The files keep `#![cfg(test)]` at the top, as before.

