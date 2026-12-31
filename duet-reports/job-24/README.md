DUET REPORT 24

**Yes: WrOS can take `loro` 1.21.3 and `rusqlite` 0.44.0 in RC37.** Tested on `duet/newer-stores-3` at `be2e7b49407bcefaa4eb1f9d1c9381162ed2a934`. All 13 tests, the whole suite and every Nix build pass. The virtual machine tests are still to run on GitHub.

# The newer stores on the round 6 draft

## The branch

- `duet/newer-stores-3` is `duet/newer-stores-2` (`906f9bcb`) with `claude/rc37-draft` at `61947c58` merged in, without a conflict. The merge is its only new commit.
- **`crates/grimoire-book`:** the draft changed `convert.rs`, `forget.rs`, `store.rs` and their tests, and the update changed `doc.rs`. Only `Cargo.toml` changed on both sides, and it has both changes. A saved change that builds on a trimmed past still comes back from `doc.rs` as "doesn't fit", and `store.rs` and `judge.rs` handle that as before.
- **Licence lists:** `tools/generate-wros-manifests.py` gave the same files again, so nothing is committed. It prints 0 packages without a notice in the Linux build.
- `docs/upstream-notice-sources.json` still has the change that report 22 asked you to look at.

## What ran

Everything here is on `be2e7b49`, inside `nix develop`, or as a Nix build.

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| Clippy, whole workspace, `-D warnings` | clean |
| Clippy, `grimoire-tui`, no default features | clean |
| Workspace tests | 4,739 pass, 2 fail because of this machine (they pass in `rust-suite`), 18 are marked to be left out |
| Driven tests | 12 of 12 pass |
| `tools/check-wros.py`, `tools/nix-gates.sh` | pass |
| Old book files, `old_books.rs` | 8 of 8 pass |
| Old Brain data, `old_stores.rs` | 5 of 5 pass |
| All of Brain's tests with `qualification` | pass |
| Job 16's tests, 5,000 rounds of each | 60,000 rounds, no fault |
| `nix build .#grimoire` | builds, 21 min |
| `rust-suite` | passes: 4,741 tests, 0 failures, 18 left out |
| `rust-suite-no-audio` | passes: 4,741 tests, 0 failures, 17 left out |
| `rust-driven-suite` | passes: 13 tests |
| `python-suite` | passes: 545 tests |
| `app-suite` | passes: 939 tests |
| The whole system (`toplevel`) | builds |

### The 13 tests

Each ran by name with `cargo test`, and again in `rust-suite`.

| Test | Result |
|---|---|
| `prose_ui_tests::actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | passes |
| `prose_ui_tests::actual_review_receipts_and_version_bound_novel_mute_preserve_original_source` | passes |
| `prose_ui_tests::completed_style_cache_is_really_painted_on_the_original_editor_then_explicitly_cleared` | passes |
| `prose_ui_tests::edits_undo_reopened_owners_and_backing_conflicts_reject_current_or_late_findings` | passes |
| `prose_ui_tests::missing_runtime_and_future_metadata_are_visible_not_fake_empty_clean_or_overwritten` | passes |
| `prose_ui_tests::original_lessons27_to29_require_actual_stats_and_engine_findings_not_navigation_or_permission` | passes |
| `prose_ui_tests::queued_requests_coalesce_and_genuine_model_work_on_an_older_edit_is_never_published` | passes |
| `prose_ui_tests::readonly_paste_help_and_rendering_cannot_execute_commands_or_restart_a_worker` | passes |
| `prose_ui_tests::real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit` | passes |
| `prose_ui_tests::real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose` | passes |
| `pdf_review::review_existing_edition_preserves_credits_untouched` | passes |
| `pdf_review::review_explicit_lookup_fills_blanks_and_f1_opens_pdf_help` | passes |
| `pdf_review::slow_open_library_resolution_cannot_overwrite_later_crossref_choice` | passes |

### The rounds

Rounds 0 to 5,000 of each, all played to the end (`WROS_BOOK_ALL=1`), with a faster build that keeps the debug checks.

| Test | Rounds with a fault |
|---|---|
| `a_forgotten_history_loses_no_words` | 0 of 5,000 |
| `two_devices_lose_nothing_and_never_choose_alone` | 0 of 5,000 |
| `power_cuts_and_shortened_histories_lose_nothing` | 0 of 5,000 |
| `three_devices_lose_nothing_and_never_choose_alone` | 0 of 5,000 |
| `a_disk_that_gets_full_in_the_middle_of_a_save_loses_nothing` | 0 of 5,000 |
| `folders_and_their_books_lose_nothing` | 0 of 5,000 |
| `chapters_that_go_while_somebody_writes_in_them_lose_nothing` | 0 of 5,000 |
| `long_scenes_lose_nothing` | 0 of 5,000 |
| `scenes_cut_in_two_and_put_together_lose_nothing` | 0 of 5,000 |
| `words_in_every_script_lose_nothing` | 0 of 5,000 |
| `random_weeks_never_lose_a_copy` | 0 of 5,000 |
| `random_weeks_with_wrong_clocks_never_lose_a_copy` | 0 of 5,000 |

## What failed, with and without the update

Nothing fails only with the update. These fail in the same way on `61947c58` without it, and pass there and here once the cause is gone:

| What | Why | With the cause gone |
|---|---|---|
| The three `pdf_review` tests, with the commands of the job as written | They start `wros-pdf-reader`, and neither command builds it. Run `cargo build --locked -p grimoire-tui --bin wros-pdf-reader` first. | pass |
| `inconclusive_probe_keeps_local_history` | This machine's git settings sign each commit, with a program that doesn't work in a test. | passes with an empty home folder |
| `drive_folder_browser_materialization_and_sync_forms_preserve_both_editors_at_all_sizes` | `nix develop` makes a longer temporary folder, and the file's name no longer fits on the 80-column form. | passes with `TMPDIR=/tmp` |

The first cause is probably also why these three failed in job 22.

**One trap:** `cargo test -p grimoire-brain --test old_stores` alone runs 0 tests and passes. It needs `--features qualification` or `--features runtime`. I ran it with `qualification`.

## What I couldn't run

- **The virtual machine tests:** this machine has no KVM, and they are yours to start.
- **The tests that are marked to be left out:** 18 in the workspace. They make files or pictures, measure speed, or need the network, a music player or an older WrOS.
- **Going back to the older versions:** job 17 did that, and I didn't repeat it.
- **Real Google Drive:** the tests use a stand-in.

## To run it again

`scripts/dev` runs a command in `nix develop` as a normal user, `scripts/rest.sh` is step 3, `scripts/rounds.sh` plays the rounds and goes on where it stopped, and `scripts/nix.sh` makes the builds. The paths in them are this machine's.
