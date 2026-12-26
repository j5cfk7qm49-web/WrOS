DUET REPORT 8

# Job 8, part B: what came of it (#283)

Draft pull request [#311](https://github.com/j5cfk7qm49-web/WrOS/pull/311), to stay a draft until RC37 is out. Part A's report follows below.

- **The owner accepted the three picks** in "Questions for the owner": one screen size, with all four kept for the installer's password screen; the tests stay in Python; one real restart for each kind of saved file that matters.
- 150 of the 342 covered lines are gone, and all 56 tests are still there. The files start the app in 66 places instead of 75. The tests take 196 seconds here instead of 443.
- **Compared with `coverage.yml`'s method:** the same 11,629 lines of Python. For the app, which that method leaves out, I counted lines in the running program. Of the 557 lines that only the old tests reached, the Rust tests reach 555. The other two are the message for a missing system program, which the old tests reached only in some runs.
- All 890 tests of the Python suite pass, on `development` and on the branch.

**Corrections to part A.** Counting lines showed steps that it called covered and that no Rust test runs in the app. They are back: copy and paste through the system's tools in the dictionary, a new scene from a saved idea in Spark, Tab in the prose review list, `f` and an older revision's text in revision notes, refusing a mute when a newer version wrote the settings, and the handoff shown when a project opens. Escape on the installer's password question stays as well: the Rust test calls the function and never presses the key.

**Two tests failed on GitHub at first, because of my cuts.** `test_password_field_help_and_back_at_four_sizes` and `test_offline_backup_queue_and_google_disconnect_confirmation_preserve_manuscript` had lost a step that also made them wait. On a slower machine they pressed a key before the app was ready for it. Both waits are back. I made both failures happen here, with a busy processor and a slow `restic`, and both tests pass that way now, as do all 56. No other wait was lost like this: I compared every wait in the old and new files that is already true when it begins.

**For whoever merges:** `docs/` wasn't on the job's list, and these pages still say that some of the tests run at four sizes or restart the app: `TESTING`, `WORKSPACES`, `WORKFLOW`, `STORY_IDENTITIES`, `UNIFIED_SHELL`, `MANUSCRIPT_FOOTNOTES`, `PASSAGE_RESTORE`, `PINS`, `JOURNAL`, `STORY_SPARK`, `WRITING_CHECKS`, `POWER_SAFETY`, `FEATURE_MATRIX`. `claude/rc37-boxes` and `claude/rc37-editor` change two words in `test_manuscript_footnote_pty.py`; take theirs.

# Job 8, part A: what the Python terminal tests check, and which Rust test checks the same (#283)

Read at `development` 193fce3. This is a report only. No test, source file or document was changed. Part B waits until pull request 301 is merged.

## In short

- **No Python file can be deleted as it is.** Each of the 25 files has checks that Rust has only in part or not at all.
- Of 1078 lines with a check, 342 are covered, 298 partly covered and 438 only here.
- Of the 438, 150 are the program's start, its normal end and calls to shared helpers, and 118 are checks after a restart. Those repeat in nearly every file, so a few real-process tests could hold them for all. The other 170 are the ones to look at one by one.
- **The biggest gap is pasting.** Many files check that pasted commands do nothing over an open page. The Rust tests mostly call `App::paste` directly and so go past the code that blocks it.
- 24 of the 25 files import helpers from another of these files, and 6 other programs do too. Move those helpers first, or deleting one file breaks the rest.

| File | Tests | Lines with a check | Covered | Partly | Only here | Of those, not start, end or restart |
| --- | --: | --: | --: | --: | --: | --: |
| `test_argon_writing_pty.py` | 2 | 34 | 6 | 14 | 14 | 5 |
| `test_backup_pty.py` | 5 | 81 | 6 | 30 | 45 | 38 |
| `test_checks_pty.py` | 5 | 92 | 24 | 29 | 39 | 12 |
| `test_export_preflight_pty.py` | 1 | 18 | 4 | 10 | 4 | 1 |
| `test_footnote_context_pty.py` | 1 | 29 | 9 | 8 | 12 | 1 |
| `test_footnote_insert_pty.py` | 1 | 16 | 0 | 8 | 8 | 0 |
| `test_footnote_navigator_pty.py` | 1 | 17 | 3 | 9 | 5 | 2 |
| `test_input_pty.py` | 3 | 18 | 0 | 1 | 17 | 15 |
| `test_installer_pty.py` | 5 | 62 | 23 | 8 | 31 | 31 |
| `test_journal_pty.py` | 2 | 53 | 16 | 17 | 20 | 6 |
| `test_knowledge_pty.py` | 1 | 49 | 22 | 16 | 11 | 1 |
| `test_lexicon_pty.py` | 3 | 41 | 20 | 14 | 7 | 1 |
| `test_local_session_privacy_pty.py` | 2 | 22 | 0 | 5 | 17 | 14 |
| `test_manuscript_footnote_pty.py` | 1 | 25 | 5 | 8 | 12 | 6 |
| `test_passage_restore_pty.py` | 2 | 33 | 13 | 14 | 6 | 0 |
| `test_pins_pty.py` | 2 | 44 | 23 | 3 | 18 | 3 |
| `test_productivity_pty.py` | 2 | 43 | 18 | 5 | 20 | 0 |
| `test_prose_pty.py` | 4 | 91 | 38 | 28 | 25 | 3 |
| `test_rc7_pty.py` | 1 | 19 | 5 | 5 | 9 | 9 |
| `test_review_notes_pty.py` | 1 | 36 | 20 | 1 | 15 | 1 |
| `test_secondary_pty.py` | 1 | 25 | 4 | 13 | 8 | 5 |
| `test_shell_pty.py` | 2 | 58 | 23 | 17 | 18 | 6 |
| `test_spark_pty.py` | 4 | 95 | 45 | 13 | 37 | 4 |
| `test_story_identity_pty.py` | 1 | 28 | 1 | 11 | 16 | 3 |
| `test_workflow_pty.py` | 3 | 49 | 14 | 11 | 24 | 3 |
| **All 25** | **56** | **1078** | **342** | **298** | **438** | **170** |

A line is counted once, whatever it holds. The 4 lines that only stop a test when its own preparation failed are left out.

## How to read the tables

- **Covered**: I read a Rust test that checks the same thing.
- **Partly**: the Rust test checks a part of it, or checks it in memory where the Python test reads the saved file, or checks the state but not the words on the screen. The note says which.
- **Only here**: no Rust test was found, or only a real process can show it. As the job asks, a restart from disk always counts as only here. Where a Rust test opens the same folder again in the same process, it is named as the nearest one.
- Most Rust tests use `Desk` in `src/ui_tests.rs`. It sends keys through the real `on_key` and draws on a pretend screen. There is no terminal, no second process and no escape code.
- The index at the end gives the file and line of every Rust test named.

## What only the Python tests protect

1. **Pastes that must do nothing.** The running app sends a paste through `dispatch_event` (`src/main.rs:1188`). Its list at `src/main.rs:1267` blocks pastes over the Pinboard, journal, scratchpad, handoff, Spark, checks, dictionary, prose, continuity, milestones, revision notes, footnotes, import, productivity and settings pages. `App::paste` (`src/app.rs:2513`) has no such guard for several of them. In Rust, a paste goes the real way only in a few tests, such as `a_paste_leaves_the_wros_settings_list_alone_and_types_in_a_field` and `backend_events_cannot_type_through_a_modal_or_treat_releases_as_typing`. If a page drops out of that list, for most of them only these Python tests notice.
2. **Leaving after a refused save.** When something can't be saved, the first Ctrl-Q says "Q again to quit anyway" and the second one leaves (`quit_or_arm`, `src/main.rs:1885`). Only `test_journal_pty.py` presses the second one. `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts` puts that message on the screen itself.
3. **The writer's history stays on the laptop.** `test_local_session_privacy_pty.py` is the only test of the app that would notice a push to a remote.
4. **Input when something dies.** `test_input_pty.py` kills the reader and the app. `crates/wros-input/tests/ownership.rs` does it with a small program of its own, not with the app.
5. **The lock.** After a lock, a new reader takes over, typing works again, and what was typed into the locker is in no output and no file.
6. **The installer's connection.** Speed, a whole password in one burst, keys typed ahead, a caller that goes away, the saved colours and the F1 help.
7. **Real backups.** A real encrypted backup, both ways to restore, cancelling a large one, a stale lock, the offline queue, and restic starting rclone without taking the keyboard.
8. **The commands.** `wros docs-audit`, `wros writingdeck lexicon`, `wros check-config`, `--help` and `--version`: what they print, their exit codes, and that they write nothing.
9. **Saved files, byte for byte.** Rust often checks the text in memory. The Python tests read the file, with its YAML.
10. **A few single things**: the real PDF export and lesson 34, typing while the real checker runs, clearing a novel's mutes, a missing register of story numbers as the page shows it, and "Source revised" in the knowledge list.

## Similar names that prove less than they say

- `wros_productivity_reroll_is_explicit_preserves_acceptance_and_pasted_commands_are_ignored` presses Ctrl-V and never pastes.
- `wros_journal_readonly_controls_cut_undo_paste…` uses Ctrl-V with the app's own clipboard, not a paste from the terminal.
- `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes` pastes in Help through `App::paste`, which drops it. In the running app that paste goes to the Help search.
- `cancellation_still_works_after_a_helper_leaves_inherited_pipes_open` stops a stand-in program, not a backup.
- `lock_handoff_has_a_public_status_and_discards_queued_driver_actions` looks for the text on the screen, not in the output or the files.

## What depends on these files

- `BINARY`, `ROOT` and `TerminalProcess` come from `test_secondary_pty.py`; `fixture` from `test_journal_pty.py`; `records` from `test_productivity_pty.py`; `quit_normally`, `PERSONAL`, `NOVEL`, `TEXT`, `check_fixture` and `open_checks` from `test_checks_pty.py`; `RUNTIME` from `test_prose_pty.py`. `inside_box` comes from `rc_vm_forms.py`.
- Outside the 25 files, these use them: `os/tests/guest-checks-probe.py`, `os/tests/test_docx_footnotes_render.py`, `os/tests/test_epub_footnotes.py`, `os/tests/test_prose_runtime.py`, `tools/capture-wros-screens.py` and `tools/measure-writing-checks.py`.
- `docs/TESTING.md`, `docs/PINS.md`, `docs/STORY_SPARK.md`, `docs/WORKSPACES.md` and `docs/WRITING_CHECKS.md` name some of them.

## A proposed order for part B

1. Move the shared helpers to one plain module, with no other change.
2. Add one Rust test that sends a real paste event over every page in the list at `src/main.rs:1267`, and one that leaves with the second Ctrl-Q.
3. Add the rows marked "partly" to the Rust test already named there. Most need one more line: read the saved file, or look for the words.
4. Make one small real-process test of start, an ordinary edit, save, quit and restart, and use it in place of the same lines everywhere.
5. Only then delete a file, one at a time, starting with those that have nothing of their own left in the last column of the table: `footnote_insert`, `passage_restore` and `productivity`. `knowledge`, `lexicon` and `review_notes` have one line each.
6. Keep `input`, `rc7`, `installer`, `backup`, `local_session_privacy`, and the command tests now in `argon_writing`, `lexicon`, `checks` and `spark`.

## Questions for the owner

Answered on 26 December: "picks are good".

1. **Four sizes with a real process?** Most of these tests run at four screen sizes, and the Rust tests already draw at those four. Options: (a) keep four, (b) one size for the real process, (c) the smallest and the largest. I'd pick (b), except for the installer, where the long password burst should keep four.
2. **Where should real-process tests live?** Options: (a) stay in Python, (b) move to `tests/driven.rs` as #283 suggests, (c) both. I'd pick (a) for now, because `tests/driven.rs` works through a driver, while these tests send the real bytes. Moving is a second step.
3. **Is reopening the folder in the same process enough for most restart checks?** Options: (a) yes, with one real restart for all, (b) no, one real restart for each kind of saved file. I'd pick (b) for the journal, Spark, productivity, knowledge and layout files, and (a) for the rest.

## What I didn't check

- Nothing was built or run. "Covered" is my reading of both tests, not a measurement. #283 asks for a coverage comparison before anything is deleted, and that is still needed.
- I read the Rust tests named here. A test I didn't find could cover a line marked "partly" or "only here", so search once more before you write a new one.
- Pull request 301 and the RC37 branches change some of these files. This report is about `development` only, so compare again when 301 is merged.

## File by file

### `test_argon_writing_pty.py`

2 tests, 34 lines with a check: 6 covered, 14 partly, 14 only here.

**`test_cli_aliases_and_local_byte_comparison_are_read_only`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 17 | `wros` and `writingdeck` print the same help and version | none | **only here** |
| 23, 26, 27 | `wros docs-audit` prints `lossless` true or false and fails when it is false | `google_docs_roundtrip_auditor_flags_lost_yaml_footnotes_and_private_notes`. Tests the comparison, not the command | **only here** |
| 28 | The command doesn't change the original file | none | **only here** |

**`test_milestone_restore_undo_continuity_help_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 38 to 40, 42, 46, 56, 57, 64 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 41 | A milestone is saved and named #1 | `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes`. Checks that one is stored, not the message | partly |
| 45 | An ordinary edit is saved with the scene's YAML | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. Checks the words only | partly |
| 47 | The comparison opens | `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes` | covered |
| 49 | Enter, a paste, Ctrl-X and Ctrl-Z in the comparison don't touch the scene | `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes`. Enter only | partly |
| 53 to 55 | `r` restores the exact file and Undo brings the changed file back, YAML included | `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes`. The text in memory, not the saved file with its YAML | partly |
| 60, 61 | A new fact is saved and the Contradictions tab opens | `argon_continuity_fact_timeline_thread_flow_preserves_editor_at_four_sizes` | covered |
| 62, 63 | F1 opens the topic and Esc comes back | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes`, `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 65 | The continuity work leaves the scene's file alone | `argon_continuity_fact_timeline_thread_flow_preserves_editor_at_four_sizes`, `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 72 to 74 | The fact and the scene are there after a restart | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 37, 66, 67, 71, 75, 76 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_backup_pty.py`

5 tests, 81 lines with a check: 6 covered, 30 partly, 45 only here.

**Helpers for all five tests**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 33, 40, 46, 48, 56, 58, 60, 61, 66, 73, 78, 81 | The rows and pages of Settings › Backups and accounts are reached by their names | `backup_settings_says_when_the_project_was_last_backed_up`, `accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery`. Two of the pages | partly |

**`test_native_setup_backup_and_restoration_preserve_original_editing_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 99 | An ordinary edit is saved | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path` | covered |
| 102 | "No repository configured" with no backup set up | none | **only here** |
| 105 | The New backup form opens | `cancelled_repository_setup_and_restore_forms_do_not_write_files_or_change_the_book`. Opens it directly and cancels | partly |
| 109, 110 | The form makes a real encrypted repository | none | **only here** |
| 113, 116 | A backup is made, restored completely and recorded as verified | none | **only here** |
| 118 | The key file is readable by its owner alone | none | **only here** |
| 121, 128, 141 | The restore form offers this project or a new folder | `backups_that_carry_settings_offer_restoring_them_too`. The request the form builds, not these words | partly |
| 123, 124 | Restoring into this project keeps today's writing | none | **only here** |
| 132 to 134 | Restoring to a new folder gives the exact file | none | **only here** |
| 145, 146 | A second restore to that folder is refused | `helper_failure_cannot_be_reported_as_a_successful_response`. Passes on that same message from a stand-in helper, the refusal itself is only here | partly |
| 148, 151, 153, 154 | Esc goes back page by page to the writing | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes`. Checks that the box is closed, not each page | partly |
| 156 | Undo still works after a backup and restores | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes`. No backup is run, and in memory only | partly |

**`test_google_authorization_paste_never_renders_and_escape_keeps_it_out_of_the_book`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 172, 176 | The form opens once the account status has been read | none | **only here** |
| 181 | The box shows [hidden] | `google_authorization_is_masked_owned_by_the_form_and_discarded_on_escape_at_all_sizes` | covered |
| 182, 183 | Neither token is in anything sent to the terminal | `google_authorization_is_masked_owned_by_the_form_and_discarded_on_escape_at_all_sizes`. Looks at the drawn rows, for the access token only | partly |
| 185 | Esc returns to the page | `google_authorization_is_masked_owned_by_the_form_and_discarded_on_escape_at_all_sizes` | covered |
| 186, 187 | No `rclone.conf` is written and the scene's file is unchanged | `google_authorization_is_masked_owned_by_the_form_and_discarded_on_escape_at_all_sizes`. Checks the form and the text in memory, not the files | partly |

**`test_cancel_stops_a_real_large_backup_and_an_explicit_retry_remains_available`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 209, 211 to 214 | Cancel stops a real 512 MiB backup and cleans up; nothing counts as verified | `cancellation_still_works_after_a_helper_leaves_inherited_pipes_open`. A stand-in helper stops, no cleaning up is checked | **only here** |
| 220 | The stale lock is removed from its own page | `backups_own_pages_say_what_their_rows_just_did`. Shows that message when it is set by hand | **only here** |
| 223 to 225 | A second try works and is the one verified backup | none | **only here** |

**`test_a_drive_backup_never_takes_the_writing_console_from_the_editor`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 257 | restic starts rclone | none | **only here** |
| 258 | The step is shown while it runs | `a_running_backup_shows_its_step_percentage_and_time_under_cancel`. With a made-up step | partly |
| 260, 262 to 264 | The app stays alive and answers keys while rclone runs, and the backup is verified | none | **only here** |

**`test_offline_backup_queue_and_google_disconnect_confirmation_preserve_manuscript`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 294, 295 | A queued backup is counted and written to `queue.json` | none | **only here** |
| 302 | A local repository is connected | none | **only here** |
| 306 to 308 | Running the queue empties it and leaves one verified backup | none | **only here** |
| 311, 314 | Back to Google Drive, after its status is read | none | **only here** |
| 313 | "reauthorization-required" is shown | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes` | covered |
| 318, 320 | Disconnect asks first, and Enter on the default cancels | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes` | covered |
| 321 | Cancel keeps `rclone.conf` | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes`. Checks that no job starts, not the file | partly |
| 324 to 326 | Confirming removes both credential files | none | **only here** |
| 327 | The scene's file is unchanged | `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes`. In memory | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 95, 158, 159, 169, 206, 252, 290 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_checks_pty.py`

5 tests, 92 lines with a check: 24 covered, 29 partly, 39 only here.

**Helpers for all five tests**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 33, 37 | Writing checks opens, and a run of the real checker ends with the expected number of suggestions | `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes`. Waits for "current suggestions" without the number | partly |

**`test_real_once_permission_unicode_source_apply_undo_restart_and_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 63, 65, 68 | Nothing has run at first; `r` asks for permission; Esc leaves it unasked | `checks_open_and_pasted_commands_cannot_consent_or_change_an_original`. Page state, not "No current result", 1 size | partly |
| 69, 74, 76 | Neither opening nor allowing once writes `checks.json` or the scene | `checks_open_and_pasted_commands_cannot_consent_or_change_an_original`, `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes` | covered |
| 70, 75 | Neither writes the personal `checks-global.json` | `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes`. Checks that no permission is held, not that the file is missing | partly |
| 72 | Once allowed, the real checker finds the one mistake | `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes` | covered |
| 73 | The finding is marked Dialogue on screen | `actual_harper_is_pinned_local_source_mapped_and_separate_from_spelling`. The finding's context, not the screen | partly |
| 77 | A check isn't counted as writing | `live_jobs_use_injected_idle_debounce_and_low_power_budget_without_typing_credit`. On a page with no prose to check | partly |
| 82 to 84 | `a` applies the fix, saves the exact file and is counted as Replace, never Typing | `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes`. The fix in memory; the count as Replace is not checked for this page | partly |
| 86, 87 | Undo gives the exact file back and is counted as Undo | `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes`, `source_navigation_and_replacement_have_different_real_postconditions` | covered |
| 95, 97 to 100 | After a restart live checks are off, permission is asked again and nothing was written | none | **only here** |

**`test_actual_once_novel_personal_mutes_and_live_permission_survive_independent_processes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 114 to 117 | Ignoring once hides the finding, writes nothing, and the next run finds it again | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase`. The report is made in the test, with no second run | partly |
| 119, 121 | A novel mute is saved and the next run finds nothing | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase`, `actual_harper_is_pinned_local_source_mapped_and_separate_from_spelling` | covered |
| 123, 124 | Clearing the novel's mutes brings the finding back | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase`. Clears only the personal ones | partly |
| 126, 128 | A confirmed personal mute is saved and gives no permission to run | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase`. Checks that live checks stay off | partly |
| 139 to 141 | In a new process and another project the personal mute holds, and permission is still asked for | none | **only here** |
| 143 | Clearing the personal mutes empties them | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase` | covered |
| 145, 149 to 151 | Allowing live checks saves both permissions, finds the mistake and leaves both scenes alone | `copied_live_novel_needs_personal_location_binding_and_revocation_is_explicit`. Both permissions, with no live run on prose | partly |
| 161, 162, 164 | A copied `checks.json` doesn't switch live checks on | none | **only here** |
| 171 | Live checks are still on after a restart, and find the mistake | none | **only here** |
| 172, 173 | `l` turns them off and takes the permission out of the file | `stopping_live_checks_is_immediate_even_when_off_preference_cannot_be_saved`. Turns them off when the file can't be saved | partly |
| 179, 180 | None of the three files holds words from the book | `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase`, `preferences_default_to_no_consent_no_creation_and_scoped_identifier_only_mutes` | covered |

**`test_future_metadata_and_external_backing_source_survive_real_analysis_and_rejected_actions`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 191 | "settings unavailable" is shown for a file from a newer version | `corrupt_future_and_external_settings_are_visible_and_never_overwritten_by_mute` | covered |
| 192 | A one-time check still runs with that file there | none | **only here** |
| 195, 196, 198 | A mute is refused and the newer file keeps its bytes | `corrupt_future_and_external_settings_are_visible_and_never_overwritten_by_mute` | covered |
| 202, 205, 206 | A fix is refused once the file changed outside, and both files keep their bytes | `backing_file_changes_refuse_an_edit_even_when_the_buffer_still_matches` | covered |
| 212 to 214 | `check-config` fails on the newer file and changes nothing | none | **only here** |

**`test_changed_original_while_a_real_worker_runs_is_rechecked_in_new_source_coordinates`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 225, 227, 229 | The writer can go back and type while the real checker runs | none | **only here** |
| 231 | The late result isn't shown | `worker_discards_inflight_old_revisions_and_keeps_only_two_pending_documents`, `changed_source_hides_marks_before_a_tick_and_cannot_apply_a_stale_diagnostic`. The queue and an old finding, each on its own | partly |
| 232, 234, 237 | A new run finds the mistake at its new column and fixes the right words | none | **only here** |

**`test_supplemental_grammar_lesson_preserves_spelling_history_and_needs_a_real_applied_fix`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 253, 255 | Lesson 40 is reached from the tutorial list | none | **only here** |
| 257, 258, 260, 262, 263 | Starting, checking and going to the passage don't finish the lesson or change the scene | `genuine_demo_grammar_lesson_needs_actual_worker_and_current_original_replacement` | covered |
| 259 | The real checker finds the mistake | `genuine_demo_grammar_lesson_needs_actual_worker_and_current_original_replacement` | covered |
| 265 | Applying the fix finishes lesson 40, keeps lesson 26 and saves the exact file | `genuine_demo_grammar_lesson_needs_actual_worker_and_current_original_replacement`. The scene in memory | partly |
| 269 | Undo gives the exact file back | `genuine_demo_grammar_lesson_needs_actual_worker_and_current_original_replacement`. In memory | partly |
| 276 to 278 | After a restart the tutorial says 2 of 50, and the files are unchanged | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 45, 47, 60, 93, 113, 138, 160, 170, 190, 223, 252, 275 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_export_preflight_pty.py`

1 test, 18 lines with a check: 4 covered, 10 partly, 4 only here.

**`test_review_preserves_original_and_export_choices_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 25, 32, 54 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 30 | An ordinary edit is saved with the scene's YAML | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. The words only | partly |
| 34, 36, 37 | The review opens and lists the lost footnote and the TODO | `export_preflight_reviews_selected_source_without_writing_at_four_sizes` | covered |
| 38, 39 | Nothing from a private note is on the screen | `export_preflight_reviews_selected_source_without_writing_at_four_sizes`. Checks the note's label, not its words | partly |
| 45, 46 | A paste, Ctrl-X, Ctrl-Z, Ctrl-S and `x` in the review change nothing and export nothing | `export_preflight_reviews_selected_source_without_writing_at_four_sizes`. Nothing is written, but none of these is pressed | partly |
| 48, 50 | F1 opens the export topic and Esc returns to the review | `f1_opens_the_help_from_anywhere_and_closes_it_again`. From the export box, not the review | partly |
| 52 | Esc returns to the export box | `export_preflight_reviews_selected_source_without_writing_at_four_sizes`, `unified_export_preflight_validates_links_assets_footnotes_privacy_and_continuity_at_four_sizes` | covered |
| 56 | Undo afterwards gives the exact file back | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 23, 58, 59 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_footnote_context_pty.py`

1 test, 29 lines with a check: 9 covered, 8 partly, 12 only here.

**`test_context_full_note_references_definition_help_undo_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 27, 52, 59 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 30, 31 | The footnote under the caret opens in the reader | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 32 | The private words aren't shown in it | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 34 | A paste, Ctrl-X, Ctrl-Z and Ctrl-S in the reader change nothing | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes`. In memory, and without Ctrl-S | partly |
| 36 | End shows the end of a long note | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 42 | "reference 2 / 2" is shown | none | **only here** |
| 44, 47, 49 | `r` selects exactly the second reference; replacing it and Undo give exact files | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes`. The selection, with no edit there | partly |
| 54, 57 | `d` opens the definition and an edit is saved | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 61 | F1 opens the "Notes & TKs" topic | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes`. Opens Help without checking which topic | partly |
| 66, 70 | Esc returns to the reader, then to the writing | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 73 | Undo gives the exact file back | `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | covered |
| 83, 86, 88, 89, 91 | After a restart the reader shows the same note and the file is unchanged | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 25, 75, 76, 81, 93, 94 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_footnote_insert_pty.py`

1 test, 16 lines with a check: 0 covered, 8 partly, 8 only here.

**`test_original_primary_secondary_typing_undo_redo_save_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 26, 30, 33 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 36, 37 | A new footnote goes in after a multibyte letter and its text is saved, in both scenes | `secondary_footnote_keeps_original_primary_undo_and_does_not_award_typing_at_four_sizes`. The second scene only | partly |
| 39 | Two Undos give the exact file back | `secondary_footnote_keeps_original_primary_undo_and_does_not_award_typing_at_four_sizes`. The second scene only | partly |
| 41 | Two Redos bring the footnote back | `secondary_footnote_keeps_original_primary_undo_and_does_not_award_typing_at_four_sizes`. One Redo | partly |
| 43 | The first scene's YAML is kept | `wros_secondary_works_at_all_four_sizes_and_saves_raw_frontmatter`. For an ordinary edit, in the second scene | partly |
| 52, 54 | After a restart the note is on the screen and both files are unchanged | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 24, 45, 46, 51, 56, 57 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_footnote_navigator_pty.py`

1 test, 17 lines with a check: 3 covered, 9 partly, 5 only here.

**`test_reference_definition_edit_undo_and_modal_help_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 24, 48 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 26 | The footnote list opens | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes` | covered |
| 30 | F1 opens the "Notes & TKs" topic | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes`. Opens Help without checking which topic | partly |
| 34, 36 | A paste in Help goes to its search, and Esc clears it | `typing_searches_every_topic_and_enter_opens_the_first`. Typed, not pasted | partly |
| 38 | Esc returns to the list | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes` | covered |
| 40, 50 | The status line names the footnote and says it is defined | none | **only here** |
| 43, 44 | `d` goes to the definition and the edit is saved | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes`. The changed line, not the whole file | partly |
| 46 | Undo gives the exact file back | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes` | covered |
| 53, 55 | Enter selects exactly the reference after multibyte words; replacing it and Undo give exact files | `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes`. The selection, with no edit there | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 22, 57, 58 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_input_pty.py`

3 tests, 18 lines with a check: 0 covered, 1 partly, 17 only here.

**`test_reader_death_rescues_both_actual_dirty_document_buffers`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 21 | The app has exactly one input reader | none | **only here** |
| 37, 39, 42 | Both scenes are open with unsaved words | `wros_secondary_crash_rescue_and_recovery_restore_both_original_documents`. Calls the rescue itself | **only here** |
| 45, 46 | The reader runs as the writer, with its own argument | none | **only here** |
| 48 to 51 | Killing the reader ends the app with code 1 and saves both scenes | `wros_secondary_crash_rescue_and_recovery_restore_both_original_documents`. Calls the rescue itself | **only here** |
| 52 | The reader is gone | none | **only here** |

**`test_editor_sigkill_cannot_leave_an_input_reader_running`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 76 | Killing the app also ends its reader | The test program `ownership.rs`. The same with its own small parent program, not with the app | partly |

**`test_private_reader_mode_rejects_bad_context_without_creating_a_project`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 88 to 91 | The reader's private mode refuses a wrong parent, prints one fixed line and makes no project | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 35, 61 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_installer_pty.py`

5 tests, 62 lines with a check: 23 covered, 8 partly, 31 only here.

**Helpers for all four tests**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 23 | The installer connects to its caller and draws "Preparing installation" | none | **only here** |
| 33, 40, 42, 44, 45 | The caller gets exactly the expected reply bytes over the socket within 8 seconds | none | **only here** |

**`test_passive_protocol_roundtrips_do_not_wait_for_a_keyboard_poll`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 59, 67, 69, 72 | 40 or more questions from the caller are answered in under 3.5 seconds, with no key pressed | none | **only here** |
| 76 to 81 | The next confirmation shows "No" first, and Enter gives `false` | `canonical_translated_choices_and_explicit_partition_consent`. In `crates/wros-installer/src/tests.rs`, without the socket | partly |

**`test_installer_uses_the_existing_saved_grimoire_custom_palette`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 92 | The palette saved in the theme file reaches the terminal as colours | `progress_and_long_explanations_share_the_grimoire_palette`. Built-in palettes only, no file is read | **only here** |

**`test_actual_fields_help_secret_back_and_explicit_no_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 101 | `CAPB backup` is answered | `canonical_translated_choices_and_explicit_partition_consent` | partly |
| 104 to 106 | The password question opens | `password_never_enters_any_size_render_and_is_erased_after_one_get` | covered |
| 108, 111, 113 | F1 shows "Installation help" and comes back | none | **only here** |
| 115 | [hidden] stands for the password | `password_never_enters_any_size_render_and_is_erased_after_one_get` | covered |
| 117, 118, 120 | The password is handed over once and is empty the second time | `password_never_enters_any_size_render_and_is_erased_after_one_get` | covered |
| 119 | The password is in nothing sent to the terminal | `password_never_enters_any_size_render_and_is_erased_after_one_get`. Checks the drawn screen, not the bytes sent | partly |
| 123 to 126, 128, 129 | A confirmation starts on "No" and gives `false` | `canonical_translated_choices_and_explicit_partition_consent` | covered |
| 130 to 132, 134 | Back answers 30 | `back_is_only_offered_when_supported_and_clears_secret_answers` | covered |
| 135 to 138, 140, 141 | The password typed before Back is gone when the question comes again | `back_is_only_offered_when_supported_and_clears_secret_answers` | covered |

**`test_backend_disconnection_stops_without_claiming_success`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 150 to 152 | When the caller goes away, the installer ends with code 1 and never says "Installation complete" | none | **only here** |

**`test_large_raw_secret_bursts_and_post_submit_typeahead_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 165 to 167, 169 to 172 | A long password that arrives in one burst is kept whole, handed over once and never shown | `password_never_enters_any_size_render_and_is_erased_after_one_get`. One key at a time | **only here** |
| 176 to 180, 183, 184 | Keys typed ahead after Enter don't answer the next question | none | **only here** |

### `test_journal_pty.py`

2 tests, 53 lines with a check: 16 covered, 17 partly, 20 only here.

**`test_saved_observations_reflection_paste_guard_undo_and_loaded_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 52, 56, 58, 60, 61 | A save records one checkpoint with real word counts under today's date | `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart` | covered |
| 63 | No invented totals are in the record | `wros_journal_negative_net_is_not_gross_deleted_or_active_time` | covered |
| 65, 71, 75, 76 | The reflection exists only once it is written, and saving it changes neither the scene nor the record | `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart` | covered |
| 74 | A paste over the journal page is ignored | none | **only here** |
| 78, 80, 82 | Undo and Redo of the reflection give exact files and leave the scene alone | `wros_journal_existing_source_yaml_undo_and_primary_ownership_are_preserved`. The text in memory | partly |
| 91 to 94 | A normal end adds one exit record and changes neither text | `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart`. Calls the end itself | partly |
| 95 | The record holds nothing from the reflection | `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart`. Checks other words | partly |
| 106, 108, 109, 111, 116, 117 | After a restart the old reflection opens, takes an edit and an Undo, and the record is unchanged | Nearest: `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart`. Opens the folder again in the same process | **only here** |

**`test_future_log_or_unknown_totals_refuse_normal_exit_and_force_warning_is_explicit`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 135 | The scene still saves with a journal from a newer version | `wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit` | covered |
| 138, 139 | Ctrl-Q is refused and says how to leave anyway | `wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit`. The refusal, without these words | partly |
| 140 | The newer journal keeps its bytes | `wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit` | covered |
| 142, 143 | A second Ctrl-Q ends the program with code 0 | none | **only here** |
| 144 to 146 | Leaving anyway keeps the journal's bytes and the scene, and makes no reflection file | `wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit`. Before leaving | partly |
| 167, 172 to 174 | With a scene that can't be read, the known scene still saves, quitting is refused and no record is made up | `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts` | covered |
| 169 | "Journal observation unavailable" is shown | `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts`. The state, not these words | partly |
| 171 | "Q again to quit anyway" is shown | `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts`. The test puts these words there itself | **only here** |
| 176, 177 | A second Ctrl-Q ends the program with code 0 | none | **only here** |
| 178 to 180 | Leaving anyway writes no record and changes no file | `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts`. Before leaving | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 48, 89, 90, 102, 114, 115, 131, 163 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_knowledge_pty.py`

1 test, 49 lines with a check: 22 covered, 16 partly, 11 only here.

**`test_character_knowledge_revision_history_filter_archive_source_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 30, 31, 60, 69, 80, 86 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 34, 35 | A fact is saved and the knowledge form opens on it | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 37 to 39 | "Knows", "After" is saved | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 41 to 43 | Changing it to "Does not know it" keeps the earlier version | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 44, 45, 50 | The kept versions are listed, and the scene is untouched | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 51 | F1 opens the topic | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 57 to 59 | The topic scrolls to its knowledge part, and F1 comes back to the versions | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes`. Opens and closes it | partly |
| 61 to 63 | Archiving, showing archived ones and taking one out of the archive | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 64 | Three earlier versions are kept after that | `knowledge_revision_archive_and_identity_refusal_keep_every_original`. Core test, two versions | partly |
| 65 to 68 | The filter finds a name and says when there is no match | `knowledge_character_filter_is_a_view_and_accepts_numeric_names_without_changing_source` | covered |
| 71 | A second, contrary entry is kept and marked "Conflicting assertion" | `explicit_knowledge_conflicts_require_same_character_fact_scene_point_and_revision`. Core test of the rule, not the words on the page | partly |
| 72, 73 | `g` opens the scene and changes nothing | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 76, 79 | An ordinary edit saves and Undo gives the exact file back | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. The words only | partly |
| 77 | "Source revised" is shown after the edit | none | **only here** |
| 78 | Esc returns to the writing | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | covered |
| 83, 84 | An export from the page holds neither the entry nor private notes | `notes_and_tks_never_reach_any_export`. Core test for private notes; knowledge entries are not in it | partly |
| 85 | The export changes neither the register nor the scene | `export_preflight_reviews_selected_source_without_writing_at_four_sizes`. The review only, and not the register | partly |
| 94 to 99 | After a restart the contrary entry and the kept versions are there, and no file changed | Nearest: `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes`. Opens the folder again in the same process | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 29, 87, 93, 100 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_lexicon_pty.py`

3 tests, 41 lines with a check: 20 covered, 14 partly, 7 only here.

**Helpers for all three tests**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 33, 37 | The dictionary opens, and the real WordNet data gives the expected number of senses | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes`, `query_paste_and_clipboard_are_input_only_and_never_execute_reader_commands` | covered |

**`test_real_senses_specific_antonyms_copy_native_unicode_paste_undo_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 45 | The WordNet files are installed (a condition, not a check of the app) | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes`. Same condition | covered |
| 54 | The selected word is taken as the query | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 55, 66 | 21 senses for "hot" | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 57 | A paste over the list is ignored and says so | `query_paste_and_clipboard_are_input_only_and_never_execute_reader_commands`. Calls the paste directly | partly |
| 58 to 60 | A sense shows its synonyms and its own antonyms, and `c` copies one | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 62, 63 | Looking up and copying change no text and count as no writing | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 67, 69 | Esc goes back step by step to the scene | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 72, 73, 75 | Pasting the word replaces the selection and counts as Paste; Undo gives the exact file back | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | covered |
| 81 to 83 | After a restart the scene is exact and the dictionary has made no checks files | none | **only here** |

**`test_cli_real_polysemy_morphology_sense_specific_antonyms_and_no_input_file_write`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 94 to 96 | The command prints 18 senses of "bank", with both meanings | `query_paste_and_clipboard_are_input_only_and_never_execute_reader_commands`. The number, on the page | partly |
| 97, 98 | Only the right sense of "hot" has "cold" as its opposite | `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes`. On the page, not the command | partly |
| 99 | "went" leads to "go" | `exception_candidates_are_explicit_index_verified_lemmas`. Core test with invented data | partly |
| 100 | The command creates no file in the home folder | none | **only here** |

**`test_lesson25_requires_real_review_and_missing_data_never_falls_back_to_invented_results`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 110, 111 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 112 to 114 | Opening and searching don't finish lesson 25 | `lesson_25_needs_a_real_sense_review_not_open_query_or_worker_completion` | covered |
| 115, 116 | Reading a sense finishes it and keeps lesson 26 | `lesson_25_needs_a_real_sense_review_not_open_query_or_worker_completion`. Without lesson 26 | partly |
| 117 | The scene and the writing record don't change | `lesson_25_needs_a_real_sense_review_not_open_query_or_worker_completion` | covered |
| 126 to 128 | Without the data it says unavailable, and makes nothing up | `unavailable_data_and_real_unknown_words_are_distinct_without_fabricated_definitions`. Sets the folder inside the app, not by `WROS_WORDNET_DIR` | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 51, 109, 125 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_local_session_privacy_pty.py`

2 tests, 22 lines with a check: 0 covered, 5 partly, 17 only here.

**Both tests: an existing remote, and a remote added while writing**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 44, 46, 54, 66, 76, 84, 89 | Nothing reaches the remote and git runs no push, fetch or pull, from start to restart | none | **only here** |
| 53, 65, 83 | The app is left running for a while so a hidden push would show | none | **only here** |
| 60 | An ordinary edit is saved with its YAML | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. The words only | partly |
| 62 | "Save this session now" makes a commit | `labels_come_from_what_actually_changed`. Core test, not the menu item | partly |
| 63, 71, 81, 85 | The Writing Sessions page opens and closes | none | **only here** |
| 67, 77 | The commit holds the words that were saved | `pending_preview_detects_same_size_edits_with_racy_git_timestamps`. Core test | partly |
| 72 | Undo gives the exact file back after a session was saved | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. Without a session | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 51, 73, 86 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_manuscript_footnote_pty.py`

1 test, 25 lines with a check: 5 covered, 8 partly, 12 only here.

**`test_real_word_pdf_export_preserves_original_edit_undo_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 32, 36, 37, 55 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 31 | An ordinary edit is saved with its YAML | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. The words only | partly |
| 34 | Choosing Word and `x` writes a .docx | `how_much_takes_a_number_and_names_the_sample`. For a sample of the book | partly |
| 35 | A Word file alone doesn't finish lesson 34 and makes no PDF | none | **only here** |
| 39, 40, 42 | The review opens, isn't blocked, and Esc returns to the export box | `export_preflight_reviews_selected_source_without_writing_at_four_sizes` | covered |
| 41 | `x` in the review exports nothing | none | **only here** |
| 43, 44, 46, 47 | The real PDF is made in the background, says it is ready and finishes lesson 34 | none | **only here** |
| 49, 50 | The Word file has real footnotes without the private note | `manuscript_docx_footnotes_are_real_related_parts_with_unique_references_and_public_content` | covered |
| 51, 56 | The export leaves the scene alone, and Undo gives the exact file back | `export_preflight_reviews_selected_source_without_writing_at_four_sizes`. The review only | partly |
| 62, 63 | After a restart the scene is exact and lesson 34 is still finished | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 28, 57, 61, 64 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_passage_restore_pty.py`

2 tests, 33 lines with a check: 13 covered, 14 partly, 6 only here.

**The same steps for a milestone and for a variant**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 26, 28, 31, 34, 40 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 33 | The draft is saved and its number is shown | `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes`. The stored draft, not the message | partly |
| 37, 38 | The comparison shows the second draft, not the first | `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes` | covered |
| 43, 47 | Ordinary edits are saved with their YAML | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. The words only | partly |
| 49 | `r` restores the draft that was reviewed | `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes` | covered |
| 50, 51 | The saved files are exact after the restore and after Undo, YAML included | `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes`. The text in memory | partly |
| 52 | `p` opens the restore of one passage | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 53 | Both wordings are shown at all four sizes | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes`. The saved wording only on wide screens | partly |
| 55, 59 | Nothing changes until it is confirmed | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 56 to 58 | F1 opens the topic and comes back; Enter on the default cancels | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 60, 61, 66 | The next passage is chosen and restored | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 67, 72 | The saved files are exact after restoring one passage and after Undo | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes`. The text in memory | partly |
| 69 | The text before the restore is kept as a variant | `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | covered |
| 71 | It is also in the history folder | `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes`. For a whole draft | partly |
| 79, 80 | After a restart the scene is exact | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 73, 74, 81, 82 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_pins_pty.py`

2 tests, 44 lines with a check: 23 covered, 3 partly, 18 only here.

**`test_real_pins_source_edit_independent_scroll_archive_paste_guard_and_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 38, 40 | (Helpers) wait for a state, open the Pinboard | `wros_pins_real_source_edit_save_and_undo_at_all_four_sizes` | covered |
| 61, 62 | Pinning a note saves one card with its source | `wros_pins_real_source_edit_save_and_undo_at_all_four_sizes` | covered |
| 64 to 66, 71 | A card held to a heading scrolls and returns to it, and is saved as anchored | `wros_pins_unique_heading_tracks_insertions_and_missing_or_duplicate_is_explicit`. From memory, not the file | covered |
| 67 to 69 | Pinning changes neither file and copies no text into the metadata | `wros_pins_real_source_edit_save_and_undo_at_all_four_sizes` | covered |
| 78, 81, 83 | A paste over the Pinboard is ignored; the next key scrolls as before | `wros_pins_plain_typing_paste_and_editor_undo_shortcuts_cannot_mutate_hidden_source`. For the sidebar, calling the paste directly | **only here** |
| 87 to 89 | An edit through the card saves the note with its unknown YAML and leaves the scene alone | `wros_pins_real_source_edit_save_and_undo_at_all_four_sizes` | covered |
| 94, 96 to 98 | Two cards of one note scroll on their own | `wros_pins_duplicate_cards_scroll_independently_and_keep_both_editors_positions` | covered |
| 100, 102, 104, 105 | Archive, trash and restore change only the card | `wros_pins_presentation_order_archive_trash_and_restart_are_metadata_only` | covered |
| 116, 117, 119 to 122 | After a restart both cards keep their places, and no file changed | Nearest: `wros_pins_presentation_order_archive_trash_and_restart_are_metadata_only`. Opens the folder again in the same process | **only here** |

**`test_corrupt_metadata_is_reported_and_never_reset_by_actual_picker`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 141 | "Pins metadata preserved" is shown | `wros_pins_unknown_corrupt_and_future_metadata_are_preserved_not_reset`. The state, not these words | partly |
| 148 | The broken file keeps its bytes | `wros_pins_unknown_corrupt_and_future_metadata_are_preserved_not_reset` | covered |
| 149, 150 | The note and the scene keep their bytes | `wros_pins_unknown_corrupt_and_future_metadata_are_preserved_not_reset`. Looks at the metadata only | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 58, 108, 109, 114, 124, 125, 139, 146, 147 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_productivity_pty.py`

2 tests, 43 lines with a check: 18 covered, 5 partly, 20 only here.

**`test_actual_origins_calendar_goals_sprint_challenge_and_loaded_process_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 50, 53, 55 | Typed, pasted and undone words are each counted once under their own name | `wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines`. The paste is called directly | covered |
| 56 | The undone paste is not in the saved file | `wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines`. In memory | partly |
| 58 | Redo is counted as Redo | `gross_keyboard_paste_replay_revision_footnote_and_native_are_distinct`. Core test of the counting | partly |
| 60, 65 | A schedule and a goal typed on their pages are saved | `wros_productivity_calendar_goal_and_all_six_pages_are_real_at_four_sizes` | covered |
| 69, 74, 75 | A word sprint starts, counts real words and ends | `wros_productivity_word_sprint_pause_resume_and_breaks_preserve_edits_and_real_time` | covered |
| 77, 82, 83 | A daily task counts only work done after it was accepted | `wros_productivity_measured_daily_completion_needs_accepted_subsequent_manuscript_work` | covered |
| 88 | None of the files holds the writer's words | `wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines` | covered |
| 90, 91 | "[Completed]" and "50 / 50" are shown | `wros_productivity_measured_daily_completion_needs_accepted_subsequent_manuscript_work`. The state, not these words | partly |
| 103 to 107 | After a restart the task, goal, sprint and rest day are as they were | Nearest: `wros_productivity_calendar_goal_and_all_six_pages_are_real_at_four_sizes`. Opens the folder again in the same process | **only here** |
| 111, 113, 117 to 120 | An edit and Undo in the second run save exactly, and the totals of both runs add up | none | **only here** |

**`test_future_ledger_keeps_original_blocks_normal_quit_and_explicit_retry_has_no_duplicate_groups`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 131 | The first word is counted | `wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines` | covered |
| 137 | "Q again to quit anyway" is shown | `wros_productivity_failed_ledger_write_keeps_pending_records_blocks_normal_quit_and_retry_is_idempotent`. The refusal, not these words | partly |
| 138 to 140 | Quitting is refused, the scene is saved and the newer file keeps its bytes | `wros_productivity_failed_ledger_write_keeps_pending_records_blocks_normal_quit_and_retry_is_idempotent` | covered |
| 143, 145 | Once the file is back, a retry adds each entry once | `wros_productivity_failed_ledger_write_keeps_pending_records_blocks_normal_quit_and_retry_is_idempotent` | covered |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 48, 95, 96, 101, 115, 116, 129, 147, 148 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_prose_pty.py`

4 tests, 91 lines with a check: 38 covered, 28 partly, 25 only here.

**Helpers for all four tests**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 38, 44, 45 | The dashboard opens, and a run of the real engine ends with results | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit`. Waits for the result, not these words | partly |
| 57, 62, 65, 67, 72, 77, 80, 81 | A row is found and chosen in the review list and in the reference list | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit`, `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose`. Choose by position | partly |

**`test_real_native_original_replace_undo_paste_guards_restart_and_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 108 | "No current result" before the first run, also after a paste | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit`. Without a paste | partly |
| 111, 113, 114 | A run changes no text and counts as no writing | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit` | covered |
| 115 | A run alone writes no review file | none | **only here** |
| 117, 119 | The review list shows the wordy phrase | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit` | covered |
| 123 | The page says that Replace changes one place | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit`. The change, not these words | partly |
| 127, 131, 133, 135 | Replace and Undo give the exact files, and are counted as such and not as typing | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit` | covered |
| 145 to 149 | After a restart the profile is kept, nothing has run, and no permission is stored | none | **only here** |

**`test_real_nabokov_once_direction_only_and_ordinary_r_does_not_reuse_consent`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 165, 170, 173 | `n` asks for permission before the model runs | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | covered |
| 168 | A paste on that question doesn't answer it | none | **only here** |
| 175, 176 | The finding is shown with no literal replacement | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | covered |
| 178 | Asking for a replacement says there is none | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives`. Nothing changes, but these words aren't checked | partly |
| 179, 182, 183 | The scene doesn't change, and an ordinary run doesn't use the permission again | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | covered |
| 184, 185 | No personal file is written and nothing is counted as writing | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives`. The permission, not the file | partly |
| 186 | The scene's file is exact | `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | covered |

**`test_real_review_receipts_survive_restart_and_future_metadata_and_missing_runtime_are_not_clean`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 200, 203, 205 to 208 | Marking a finding as reviewed saves a receipt with none of the writer's words | `actual_review_receipts_and_version_bound_novel_mute_preserve_original_source` | covered |
| 216, 218, 219 | After a restart the same finding still counts as reviewed | Nearest: `actual_review_receipts_and_version_bound_novel_mute_preserve_original_source`. Opens the folder again in the same process | **only here** |
| 231, 233, 235, 236, 239 | With newer files and no engine the page says "unavailable", never "nothing found" | `missing_runtime_and_future_metadata_are_visible_not_fake_empty_clean_or_overwritten`. The states, some of the words | partly |
| 240 to 242 | The newer files and the scene keep their bytes | `missing_runtime_and_future_metadata_are_visible_not_fake_empty_clean_or_overwritten` | covered |
| 243 | Nothing is counted as writing | none | **only here** |

**`test_material_reference_prepare_save_restart_actual_comparison_lesson30_and_metadata_only_delete`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 260, 262, 264 | Lesson 30 opens the reference page | `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose` | covered |
| 269, 271, 272, 274, 277 to 280 | A reference is prepared, then saved, from enough material and with no words from the book; the lesson isn't finished yet | `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose` | covered |
| 270, 276 | Nothing is written before the save, and one profile after it | `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose`. In memory | partly |
| 289, 293, 295, 298 to 300 | After a restart the saved reference is unchanged, and comparing with it finishes lesson 30 | Nearest: `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose`. Opens the folder again in the same process | **only here** |
| 302, 304 to 306 | Deleting the reference removes only it and doesn't use its number again | `deletion_does_not_replay_ids_or_delete_sources_and_invalid_numbers_are_rejected`. Core test, without the page | partly |
| 307 | None of it counts as typing | `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit`. For a run, not a reference | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 105, 143, 161, 198, 215, 229, 258, 287 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_rc7_pty.py`

1 test, 19 lines with a check: 5 covered, 5 partly, 9 only here.

**Helpers and test_lock_retires_the_reader_and_discards_credentials_and_typeahead**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 18 | The app starts and draws | none | **only here** |
| 20, 22, 24 | Settings and its System page open | `settings_pages_are_reached_by_name_and_drawn_as_their_snapshots`. In `tests/driven.rs` | covered |
| 61 | The app has exactly one input reader | none | **only here** |
| 63, 66 | "Lock writing session" is found and chosen | `lock_handoff_has_a_public_status_and_discards_queued_driver_actions`. In `tests/driven.rs`, presses the row by its name | partly |
| 64 | "System status refreshed locally." is shown first | none | **only here** |
| 68, 71 | The app shows the locker, then "Writing session unlocked" | `lock_handoff_has_a_public_status_and_discards_queued_driver_actions` | covered |
| 69 | No reader is left while the screen is locked | The test program `ownership.rs`. For a small parent program, not the app | **only here** |
| 73, 74 | A new reader takes its place after the lock | The test program `ownership.rs`. For a small parent program, not the app | **only here** |
| 76, 78, 80 | Esc goes back page by page to the writing | `lock_handoff_has_a_public_status_and_discards_queued_driver_actions`. Not page by page | partly |
| 83 | Typing works again after the lock and is saved | none | **only here** |
| 85, 88 | What was typed into the locker is in nothing the app drew and in no file | `lock_handoff_has_a_public_status_and_discards_queued_driver_actions`. That queued text isn't on the screen | **only here** |

### `test_review_notes_pty.py`

1 test, 36 lines with a check: 20 covered, 1 partly, 15 only here.

**`test_annotations_reanchor_undo_status_restart_and_original_bytes_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 35 | The scene is opened by its name | none | **only here** |
| 38, 40, 43 to 46 | A note is written on a passage, saved with its quote, and the scene is untouched | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | covered |
| 49, 51, 54 | It is set to in progress, and the passage is opened and changed | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | covered |
| 57, 59, 61, 62, 64 to 66 | The note says its passage changed, asks before moving to the new one, and finishes lesson 32 | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | covered |
| 68 | It is marked as resolved | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | covered |
| 69 | "Resolved saved" is shown | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes`. The state, not these words | partly |
| 75, 79, 82 | Esc returns to the writing, and Undo gives the exact file back | `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | covered |
| 92, 94 to 98, 100, 102 | After a restart the note, its history and its older revision are shown, and the scene is unchanged | Nearest: `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes`. Opens the folder again in the same process | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 33, 84, 85, 90, 104, 105 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_secondary_pty.py`

1 test, 25 lines with a check: 4 covered, 13 partly, 8 only here.

**Helpers that nearly every other file uses too**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 75, 94, 97, 104, 108 | (Helpers) wait for words on the real screen, for them to go, or for text sent to the terminal | none | **only here** |

**`test_real_f11_paste_save_undo_redo_and_quit_at_all_required_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 131 | F11 and the picker open the second scene beside the first | `wros_secondary_works_at_all_four_sizes_and_saves_raw_frontmatter`. The F11 key is made in the test, so the escape code is only here | partly |
| 134, 135 | Saving the second scene writes it and leaves the first file's bytes alone | `wros_secondary_works_at_all_four_sizes_and_saves_raw_frontmatter` | covered |
| 139, 142 | Shift-Tab goes back to the first scene, which saves; the second keeps its words | `wros_secondary_and_primary_have_independent_undo_selection_and_clipboard`. 1 size | covered |
| 141, 144, 146, 147, 149 | Undo and Redo work for each scene on its own, and each save gives the exact bytes | `wros_secondary_and_primary_have_independent_undo_selection_and_clipboard`. Checks the text in memory, not each saved file | partly |
| 155, 157 to 159 | `layout.json` on disk has version 3, both documents and the active editor | `wros_secondary_workspace_restart_restores_both_selections_free_scroll_size_and_focus`. Reopens the layout and never reads the file's fields | partly |
| 156 | `pin_ids` is empty in the saved layout | `v2_migrates_to_v3_without_rewriting_and_pin_sets_preserve_opaque_ids`. Core test, not after a real quit | partly |
| 160, 161 | Both files hold their words after F11 off, F11 on and a quit | `wros_secondary_hiding_and_strict_focus_never_discard_or_focus_hidden_text`. Hides and shows without saving | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 128, 151, 152 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_shell_pty.py`

2 tests, 58 lines with a check: 23 covered, 17 partly, 18 only here.

**`test_native_account_and_service_availability_views_preserve_real_editing_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 30 | An ordinary edit is saved | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path` | covered |
| 33, 36, 39, 45, 51 | Settings opens the accounts pages by name | `accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery` | covered |
| 40 | The real list of local accounts is read | none | **only here** |
| 43 | A paste over Settings changes nothing | `a_paste_leaves_the_wros_settings_list_alone_and_types_in_a_field`, `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 52 | "Google Drive is not connected" and "No repository configured" | `accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery`. The first of the two | partly |
| 54, 55 | The page says where backups go and offers no Google sign-up | `accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery`. Similar words | partly |
| 57, 58 | Looking at the pages changes no scene and makes no `google.json` | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo`. The text in memory, not `google.json` | partly |
| 63 | The screen has the size asked for (only when taking pictures) | none | **only here** |
| 73, 77, 79, 80 | Esc goes back page by page to the writing | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 84, 86 | The caret, the text and Undo are as before | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 90 | Nothing makes an `annotations.json` | none | **only here** |

**`test_native_settings_preserve_actual_cursor_undo_sources_and_user_preferences_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 105 | An ordinary edit is saved | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path` | covered |
| 108, 110, 118, 126, 138, 140 | The system pages open and close by name | `a_narrow_console_lists_every_system_page`, `settings_pages_are_reached_by_name_and_drawn_as_their_snapshots`. In `tests/driven.rs`, by a driver | partly |
| 114, 120, 128, 130, 131 | Wi-Fi, low power, brightness and warm screen say what this machine really has | `warm_screen_missing_service_has_no_preview_and_leaves_writing_available`, `unified_settings_power_confirmation_and_display_unavailability_are_honest`. An invented machine, other words | partly |
| 122 | Suspend says why it isn't available | `unavailable_suspend_never_reaches_the_worker_and_retains_editors_at_four_sizes` | covered |
| 124, 134 | None of it changes the scene | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 136 | The warm screen page opens | `warm_screen_missing_service_has_no_preview_and_leaves_writing_available` | covered |
| 142, 143 | Esc closes Settings | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 147, 148, 150 | The caret is where it was, and typing and Undo save the exact files | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | covered |
| 152 | Redo saves the exact file | `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo`. Undo only | partly |
| 157, 159, 160 | Preferences are in the user's own `wros/ui.json`, not in the book | `invalid_preferences_do_not_replace_the_previous_state`. In the wros-shell crate, the format only | **only here** |
| 167, 169, 173 | After a restart Settings opens again and the scene is exact | none | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 26, 88, 89, 101, 154, 155, 165, 171, 172 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_spark_pty.py`

4 tests, 95 lines with a check: 45 covered, 13 partly, 37 only here.

**`test_real_modes_rerolls_paste_guard_favorites_daily_saved_original_and_loaded_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 45, 48 | Spark opens with its numbers and says where its ideas come from | `opening_spark_is_read_only_and_does_not_generate_or_change_manuscript`, `provenance_and_context_help_are_real_scrollable_offline_content` | covered |
| 49 | A paste over Spark makes nothing and writes nothing | none | **only here** |
| 51 | A key that isn't a choice says "Choose 1, 2, 3 or 4" | `opening_spark_is_read_only_and_does_not_generate_or_change_manuscript`. That nothing is made at first, not this key | partly |
| 53, 55, 59, 60, 62 | Each of the first three modes makes its own kind of idea | `real_keys_generate_all_four_modes_and_independent_joint_rerolls` | covered |
| 57 | An idea is saved as a note | `save_creates_one_markdown_original_and_retry_preserves_later_writer_edits` | covered |
| 65, 67, 68, 70, 72, 73, 75, 77, 78 | A new draw of the plot, the exercise or both changes only that part | `real_keys_generate_all_four_modes_and_independent_joint_rerolls` | covered |
| 81 | A favourite is kept and its note is saved | `favorite_history_recall_and_dismissal_are_persisted_references_only`, `save_creates_one_markdown_original_and_retry_preserves_later_writer_edits` | covered |
| 88 | The plot and the exercise are both on the screen | `static_combined_view_scrolls_and_preserves_sources_at_four_terminal_sizes`. Not which plot and exercise | partly |
| 95, 100, 102, 103 | The daily idea stays the same, and a new draw leaves its file alone | `daily_is_frozen_across_real_controller_reopen_date_rollover_and_reroll_branch` | covered |
| 113, 114, 116, 117, 119, 120, 130 | After a restart the daily idea, the favourite and the saved note are exact | Nearest: `daily_is_frozen_across_real_controller_reopen_date_rollover_and_reroll_branch`. Opens the folder again in the same process | **only here** |
| 124, 126, 131, 133 | The saved note is opened by name, edited and undone; its words don't get into Spark's own file, and no other file changed | none | **only here** |
| 139 to 141 | `wros check-config` passes, prints the Spark schema and changes no file | `r148_check_config_accepts_large_settings_and_leaves_files_unchanged`. Calls the function, not the command | partly |

**`test_prepared_export_failure_visible_status_real_retry_and_empty_independent_scene`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 154 | "Spark action not completed" is shown | `failed_source_export_has_one_prepared_receipt_and_real_retry_keeps_original_scene`. The state, not these words | partly |
| 155, 156, 158, 161, 162 | A save that fails leaves one receipt, and a retry finishes that one | `failed_source_export_has_one_prepared_receipt_and_real_retry_keeps_original_scene` | covered |
| 157, 165 | The file in the way isn't touched, and the note is there in the end | `failed_source_export_has_one_prepared_receipt_and_real_retry_keeps_original_scene`. The receipt | partly |
| 168 to 170, 173 to 175 | A new experiment is an empty scene, left out of the book, and takes text of its own | `new_experiment_is_empty_compile_excluded_and_independent_of_the_original` | covered |

**`test_corrupt_future_state_is_displayed_and_preserved_in_ui_and_read_only_cli`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 194, 195 | Spark says that it is unavailable, and that an action wasn't done | `future_spark_metadata_is_reported_and_generation_cannot_reset_favorites`. For a newer version, not a broken file | partly |
| 199 | The file keeps its bytes | `future_spark_metadata_is_reported_and_generation_cannot_reset_favorites`. The same | covered |
| 200 | The scene keeps its bytes | `future_spark_metadata_is_reported_and_generation_cannot_reset_favorites`. Looks at Spark's file | partly |
| 205, 206 | `wros check-config` fails on that file and changes nothing | none | **only here** |

**`test_real_spark_linked_active_sprint_normal_quit_restart_and_metadata_publication_failure`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 219, 222, 223, 225 to 227 | A sprint starts from an idea, is timed in minutes and names its source | `sprint_action_starts_real_monotonic_timer_with_reference_but_never_completes_creative_task` | covered |
| 233 to 235 | Quitting is refused while the sprint can't be saved, and the outside file keeps its bytes | `active_sprint_metadata_failure_preserves_external_bytes_and_blocks_normal_quit` | covered |
| 236 | The scene keeps its bytes | `active_sprint_metadata_failure_preserves_external_bytes_and_blocks_normal_quit`. Looks at the sprint's file | partly |
| 241 | Once the file is back, the sprint goes on | none | **only here** |
| 246, 247 | A normal end saves the time so far and the source | `active_sprint_normal_quit_records_elapsed_and_restart_needs_explicit_resume` | covered |
| 248 | The scene keeps its bytes | `active_sprint_normal_quit_records_elapsed_and_restart_needs_explicit_resume`. Looks at the sprint | partly |
| 255, 256, 260, 261 | After a restart the sprint is paused and gets no time for the pause | Nearest: `active_sprint_normal_quit_records_elapsed_and_restart_needs_explicit_resume`. Opens the folder again in the same process | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 43, 105, 106, 111, 128, 129, 152, 177, 178, 192, 197, 198, 216, 243, 244, 253, 258, 259 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_story_identity_pty.py`

1 test, 28 lines with a check: 1 covered, 11 partly, 16 only here.

**`test_lost_registry_cannot_reuse_an_id_and_original_registry_recovers_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 29, 31 | Steps on the way: a page, a scene or a message is on the screen | The tests named in this table go the same way, mostly by calling the page; not these words | partly |
| 30 | A milestone is saved | `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes` | covered |
| 36 | The second scene has a number of its own | `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids`. In `crates/grimoire-core/tests/story_identity.rs` | partly |
| 41 to 43 | With the register gone, the page names it and opens no comparison | `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids`. That core refuses, not what the page does | **only here** |
| 45, 46 | No scene, milestone or new register is written | `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids`. Without the app | partly |
| 50 to 52 | F1 and Esc still work there | `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes`. With the register in place | partly |
| 55, 56 | Writing, saving and Undo still work without the register | `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path`. With the register in place | partly |
| 59 | The old register is still there to put back | `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids`. The numbers, not a copy of the file | partly |
| 65 to 69 | With the register back, a new run compares and restores the second scene and not the first | Nearest: `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes`. Opens the folder again in the same process | **only here** |
| 70, 71 | The first scene, the milestone and the numbers are unchanged | Nearest: `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids`. Opens the folder again in the same process | **only here** |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 28, 32, 40, 57, 62, 72 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

### `test_workflow_pty.py`

3 tests, 49 lines with a check: 14 covered, 11 partly, 24 only here.

**`test_original_scratch_promotion_handoff_and_real_loaded_restart_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 38, 43, 45 to 47, 49 | A scratch note is saved, linked to its scene and copied to a note; the first one stays | `wros_workflow_four_size_multi_note_scene_link_and_original_preserving_promotion` | covered |
| 48 | The index holds none of the words | `notes_are_independent_plaintext_and_roundtrip_refs`. Core test | partly |
| 53, 58 | The handoff is written, saved and set to show on opening | `wros_workflow_handoff_four_size_actual_original_reopen_and_context_resume` | covered |
| 59 | The index holds none of the handoff's words | `handoff_prose_is_original_only_and_ready_requires_saved_nonempty`. Core test | partly |
| 63 to 65, 67 | Quitting changes none of the files | `wros_workflow_four_size_multi_note_scene_link_and_original_preserving_promotion`. Before a quit | partly |
| 68 | Notes alone make no journal record | none | **only here** |
| 74, 75, 79 to 82 | After a restart the handoff is shown, and leads back to the scene | Nearest: `wros_workflow_handoff_four_size_actual_original_reopen_and_context_resume`. Opens the folder again in the same process | **only here** |
| 86, 88, 92, 93 | The handoff takes an edit and an Undo in the second run, and the notes are unchanged | Nearest: `wros_workflow_handoff_four_size_actual_original_reopen_and_context_resume`. Opens the folder again in the same process | **only here** |

**`test_future_workflow_preserves_metadata_and_allows_only_explicit_original_handoff_editing`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 114, 120 | The handoff can still be written, with its YAML, when the index is from a newer version | none | **only here** |
| 118, 119 | The newer index keeps its bytes, and no scratch note is made | `wros_workflow_unknown_future_state_never_creates_scratch_sources_or_rewrites_metadata` | covered |
| 121 | The scene keeps its bytes | `wros_workflow_unknown_future_state_never_creates_scratch_sources_or_rewrites_metadata`. Looks at the index and the notes | partly |

**`test_real_starter_secondary_pin_set_and_external_layout_preservation_at_four_sizes`**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 138, 139 | A starter opens a real note beside the scene and leaves the scene alone | `wros_workflow_starters_populate_real_original_panes_without_replacing_existing_prose` | covered |
| 144 | An empty set of pins is saved in the layout file | `wros_workflow_workspace_pin_picker_cancel_and_save_are_explicit`. The state in memory | partly |
| 148 | "Starter not applied:" is shown | `wros_workflow_starter_refuses_unknown_or_concurrently_changed_layout_before_creating_sources`. The refusal, not these words | partly |
| 152, 153 | The outside layout keeps its bytes, and no planning note is made | `wros_workflow_starter_refuses_unknown_or_concurrently_changed_layout_before_creating_sources` | covered |
| 154, 155 | The earlier note and the scene keep their bytes | `wros_workflow_starter_refuses_unknown_or_concurrently_changed_layout_before_creating_sources`. The layout and the new note | partly |

**Every run of the program in this file**

| Lines | What is checked | Rust test | Result |
| --- | --- | --- | --- |
| 34, 61, 62, 90, 91, 110, 116, 117, 134, 150, 151 | The program starts, draws, and ends by itself with exit code 0; or a shared helper from above is called | none | **only here** |

## Index of the Rust tests named

| Rust test | Where |
| --- | --- |
| `a_narrow_console_lists_every_system_page` | `tests/driven.rs:538` |
| `a_paste_leaves_the_wros_settings_list_alone_and_types_in_a_field` | `src/ui_tests.rs:14302` |
| `a_running_backup_shows_its_step_percentage_and_time_under_cancel` | `src/shell_ui_tests.rs:3020` |
| `accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery` | `src/shell_ui_tests.rs:887` |
| `active_sprint_metadata_failure_preserves_external_bytes_and_blocks_normal_quit` | `src/spark_ui_tests.rs:410` |
| `active_sprint_normal_quit_records_elapsed_and_restart_needs_explicit_resume` | `src/spark_ui_tests.rs:435` |
| `actual_harper_is_pinned_local_source_mapped_and_separate_from_spelling` | `crates/grimoire-core/src/diagnostics/tests.rs:386` |
| `actual_nabokov_permission_is_separate_one_run_and_rewrites_are_not_literal_alternatives` | `src/prose_ui_tests.rs:173` |
| `actual_review_receipts_and_version_bound_novel_mute_preserve_original_source` | `src/prose_ui_tests.rs:331` |
| `actual_worker_permission_current_unicode_highlight_apply_and_undo_at_four_sizes` | `src/checks_ui_tests.rs:108` |
| `annotation_creation_revision_status_reanchor_tutorial_and_undo_at_four_sizes` | `src/review_notes_ui_tests.rs:36` |
| `argon_continuity_fact_timeline_thread_flow_preserves_editor_at_four_sizes` | `src/argon_writing_ui_tests.rs:582` |
| `argon_milestone_comparison_restore_undo_and_durable_identity_at_four_sizes` | `src/argon_writing_ui_tests.rs:503` |
| `back_is_only_offered_when_supported_and_clears_secret_answers` | `crates/wros-installer/src/tests.rs:171` |
| `backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path` | `src/ui_tests.rs:1796` |
| `backing_file_changes_refuse_an_edit_even_when_the_buffer_still_matches` | `src/checks_ui_tests.rs:191` |
| `backup_settings_says_when_the_project_was_last_backed_up` | `src/backup_ui_tests.rs:201` |
| `backups_own_pages_say_what_their_rows_just_did` | `src/backup_ui_tests.rs:544` |
| `backups_that_carry_settings_offer_restoring_them_too` | `src/backup_ui_tests.rs:280` |
| `cancellation_still_works_after_a_helper_leaves_inherited_pipes_open` | `src/backup_service.rs:856` |
| `cancelled_repository_setup_and_restore_forms_do_not_write_files_or_change_the_book` | `src/backup_ui_tests.rs:46` |
| `canonical_translated_choices_and_explicit_partition_consent` | `crates/wros-installer/src/tests.rs:98` |
| `changed_source_hides_marks_before_a_tick_and_cannot_apply_a_stale_diagnostic` | `src/checks_ui_tests.rs:171` |
| `checks_open_and_pasted_commands_cannot_consent_or_change_an_original` | `src/checks_ui_tests.rs:78` |
| `copied_live_novel_needs_personal_location_binding_and_revocation_is_explicit` | `src/checks_ui_tests.rs:492` |
| `corrupt_future_and_external_settings_are_visible_and_never_overwritten_by_mute` | `src/checks_ui_tests.rs:314` |
| `daily_is_frozen_across_real_controller_reopen_date_rollover_and_reroll_branch` | `src/spark_ui_tests.rs:187` |
| `deletion_does_not_replay_ids_or_delete_sources_and_invalid_numbers_are_rejected` | `crates/grimoire-core/src/voice_profile.rs:526` |
| `exception_candidates_are_explicit_index_verified_lemmas` | `crates/grimoire-core/src/lexicon.rs:527` |
| `explicit_knowledge_conflicts_require_same_character_fact_scene_point_and_revision` | `crates/grimoire-core/src/knowledge.rs:271` |
| `export_preflight_reviews_selected_source_without_writing_at_four_sizes` | `src/ui_tests.rs:5070` |
| `f1_opens_the_help_from_anywhere_and_closes_it_again` | `src/ui_tests.rs:5310` |
| `failed_source_export_has_one_prepared_receipt_and_real_retry_keeps_original_scene` | `src/spark_ui_tests.rs:472` |
| `favorite_history_recall_and_dismissal_are_persisted_references_only` | `src/spark_ui_tests.rs:165` |
| `footnote_context_dock_scroll_modal_navigation_original_edit_and_undo_at_four_sizes` | `src/footnote_context_ui_tests.rs:16` |
| `footnote_navigation_guards_modal_input_and_edits_the_original_definition_at_four_sizes` | `src/footnote_navigator_ui_tests.rs:13` |
| `future_spark_metadata_is_reported_and_generation_cannot_reset_favorites` | `src/spark_ui_tests.rs:457` |
| `genuine_demo_grammar_lesson_needs_actual_worker_and_current_original_replacement` | `src/checks_ui_tests.rs:569` |
| `google_account_lifecycle_and_offline_queue_views_preserve_both_editors_at_all_sizes` | `src/backup_ui_tests.rs:360` |
| `google_authorization_is_masked_owned_by_the_form_and_discarded_on_escape_at_all_sizes` | `src/backup_ui_tests.rs:9` |
| `google_docs_roundtrip_auditor_flags_lost_yaml_footnotes_and_private_notes` | `crates/grimoire-core/src/cloud.rs:373` |
| `gross_keyboard_paste_replay_revision_footnote_and_native_are_distinct` | `crates/grimoire-core/src/productivity.rs:1098` |
| `handoff_prose_is_original_only_and_ready_requires_saved_nonempty` | `crates/grimoire-core/src/workflow.rs:758` |
| `helper_failure_cannot_be_reported_as_a_successful_response` | `src/backup_service.rs:821` |
| `how_much_takes_a_number_and_names_the_sample` | `src/ui_tests.rs:5155` |
| `invalid_preferences_do_not_replace_the_previous_state` | `crates/wros-shell/src/lib.rs:528` |
| `knowledge_character_filter_is_a_view_and_accepts_numeric_names_without_changing_source` | `src/knowledge_ui_tests.rs:245` |
| `knowledge_create_edit_retained_versions_archive_help_and_source_preserve_writing_at_four_sizes` | `src/knowledge_ui_tests.rs:51` |
| `knowledge_revision_archive_and_identity_refusal_keep_every_original` | `crates/grimoire-core/src/knowledge.rs:291` |
| `labels_come_from_what_actually_changed` | `crates/grimoire-core/src/sessions.rs:2340` |
| `lesson_25_needs_a_real_sense_review_not_open_query_or_worker_completion` | `src/lexicon_ui_tests.rs:198` |
| `live_jobs_use_injected_idle_debounce_and_low_power_budget_without_typing_credit` | `src/checks_ui_tests.rs:388` |
| `lock_handoff_has_a_public_status_and_discards_queued_driver_actions` | `tests/driven.rs:378` |
| `manuscript_docx_footnotes_are_real_related_parts_with_unique_references_and_public_content` | `crates/grimoire-core/src/export.rs:3096` |
| `missing_or_empty_registry_never_reassigns_historical_milestone_or_variant_ids` | `crates/grimoire-core/tests/story_identity.rs:34` |
| `missing_runtime_and_future_metadata_are_visible_not_fake_empty_clean_or_overwritten` | `src/prose_ui_tests.rs:304` |
| `new_experiment_is_empty_compile_excluded_and_independent_of_the_original` | `src/spark_ui_tests.rs:273` |
| `notes_and_tks_never_reach_any_export` | `crates/grimoire-core/src/export.rs:3941` |
| `notes_are_independent_plaintext_and_roundtrip_refs` | `crates/grimoire-core/src/workflow.rs:597` |
| `once_novel_and_personal_mutes_are_distinct_and_do_not_store_a_phrase` | `src/checks_ui_tests.rs:240` |
| `opening_spark_is_read_only_and_does_not_generate_or_change_manuscript` | `src/spark_ui_tests.rs:62` |
| `passage_review_defaults_cancel_then_restores_only_selected_wording_with_undo_at_four_sizes` | `src/argon_writing_ui_tests.rs:306` |
| `password_never_enters_any_size_render_and_is_erased_after_one_get` | `crates/wros-installer/src/tests.rs:127` |
| `pending_preview_detects_same_size_edits_with_racy_git_timestamps` | `crates/grimoire-core/src/sessions.rs:2279` |
| `preferences_default_to_no_consent_no_creation_and_scoped_identifier_only_mutes` | `crates/grimoire-core/src/diagnostics/tests.rs:452` |
| `progress_and_long_explanations_share_the_grimoire_palette` | `crates/wros-installer/src/tests.rs:246` |
| `provenance_and_context_help_are_real_scrollable_offline_content` | `src/spark_ui_tests.rs:558` |
| `query_paste_and_clipboard_are_input_only_and_never_execute_reader_commands` | `src/lexicon_ui_tests.rs:113` |
| `r148_check_config_accepts_large_settings_and_leaves_files_unchanged` | `src/ui_tests.rs:17171` |
| `real_keys_generate_all_four_modes_and_independent_joint_rerolls` | `src/spark_ui_tests.rs:79` |
| `real_prose_current_unicode_original_replace_and_exact_undo_at_four_sizes_without_typing_credit` | `src/prose_ui_tests.rs:61` |
| `real_selected_material_voice_is_not_completed_by_prepare_save_or_menu_only_and_stores_no_prose` | `src/prose_ui_tests.rs:481` |
| `real_wordnet_sense_specific_antonym_copy_and_native_unicode_paste_undo_at_four_sizes` | `src/lexicon_ui_tests.rs:39` |
| `restoring_a_second_milestone_or_variant_uses_exactly_the_reviewed_snapshot_at_four_sizes` | `src/argon_writing_ui_tests.rs:261` |
| `save_creates_one_markdown_original_and_retry_preserves_later_writer_edits` | `src/spark_ui_tests.rs:205` |
| `secondary_footnote_keeps_original_primary_undo_and_does_not_award_typing_at_four_sizes` | `src/footnote_insert_ui_tests.rs:152` |
| `settings_pages_are_reached_by_name_and_drawn_as_their_snapshots` | `tests/driven.rs:502` |
| `source_navigation_and_replacement_have_different_real_postconditions` | `src/checks_ui_tests.rs:212` |
| `sprint_action_starts_real_monotonic_timer_with_reference_but_never_completes_creative_task` | `src/spark_ui_tests.rs:367` |
| `static_combined_view_scrolls_and_preserves_sources_at_four_terminal_sizes` | `src/spark_ui_tests.rs:113` |
| `stopping_live_checks_is_immediate_even_when_off_preference_cannot_be_saved` | `src/checks_ui_tests.rs:372` |
| `typing_searches_every_topic_and_enter_opens_the_first` | `src/ui_tests.rs:5434` |
| `unavailable_data_and_real_unknown_words_are_distinct_without_fabricated_definitions` | `src/lexicon_ui_tests.rs:156` |
| `unavailable_suspend_never_reaches_the_worker_and_retains_editors_at_four_sizes` | `src/shell_ui_tests.rs:1201` |
| `unified_export_preflight_validates_links_assets_footnotes_privacy_and_continuity_at_four_sizes` | `src/ui_tests.rs:5040` |
| `unified_settings_power_confirmation_and_display_unavailability_are_honest` | `src/shell_ui_tests.rs:566` |
| `unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo` | `src/shell_ui_tests.rs:374` |
| `v2_migrates_to_v3_without_rewriting_and_pin_sets_preserve_opaque_ids` | `crates/grimoire-core/src/workspaces.rs:481` |
| `warm_screen_missing_service_has_no_preview_and_leaves_writing_available` | `src/shell_ui_tests.rs:1136` |
| `worker_discards_inflight_old_revisions_and_keeps_only_two_pending_documents` | `crates/grimoire-core/src/diagnostics/tests.rs:535` |
| `wros_journal_existing_source_yaml_undo_and_primary_ownership_are_preserved` | `src/ui_tests.rs:11339` |
| `wros_journal_negative_net_is_not_gross_deleted_or_active_time` | `src/ui_tests.rs:11301` |
| `wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart` | `src/ui_tests.rs:11210` |
| `wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit` | `src/ui_tests.rs:11462` |
| `wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts` | `src/ui_tests.rs:11899` |
| `wros_pins_duplicate_cards_scroll_independently_and_keep_both_editors_positions` | `src/ui_tests.rs:10269` |
| `wros_pins_plain_typing_paste_and_editor_undo_shortcuts_cannot_mutate_hidden_source` | `src/ui_tests.rs:10683` |
| `wros_pins_presentation_order_archive_trash_and_restart_are_metadata_only` | `src/ui_tests.rs:10368` |
| `wros_pins_real_source_edit_save_and_undo_at_all_four_sizes` | `src/ui_tests.rs:10223` |
| `wros_pins_unique_heading_tracks_insertions_and_missing_or_duplicate_is_explicit` | `src/ui_tests.rs:10483` |
| `wros_pins_unknown_corrupt_and_future_metadata_are_preserved_not_reset` | `src/ui_tests.rs:10408` |
| `wros_productivity_calendar_goal_and_all_six_pages_are_real_at_four_sizes` | `src/ui_tests.rs:13102` |
| `wros_productivity_failed_ledger_write_keeps_pending_records_blocks_normal_quit_and_retry_is_idempotent` | `src/ui_tests.rs:13648` |
| `wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines` | `src/ui_tests.rs:12745` |
| `wros_productivity_measured_daily_completion_needs_accepted_subsequent_manuscript_work` | `src/ui_tests.rs:13214` |
| `wros_productivity_word_sprint_pause_resume_and_breaks_preserve_edits_and_real_time` | `src/ui_tests.rs:13526` |
| `wros_secondary_and_primary_have_independent_undo_selection_and_clipboard` | `src/ui_tests.rs:9191` |
| `wros_secondary_crash_rescue_and_recovery_restore_both_original_documents` | `src/ui_tests.rs:9864` |
| `wros_secondary_hiding_and_strict_focus_never_discard_or_focus_hidden_text` | `src/ui_tests.rs:9249` |
| `wros_secondary_works_at_all_four_sizes_and_saves_raw_frontmatter` | `src/ui_tests.rs:9150` |
| `wros_secondary_workspace_restart_restores_both_selections_free_scroll_size_and_focus` | `src/ui_tests.rs:9563` |
| `wros_workflow_four_size_multi_note_scene_link_and_original_preserving_promotion` | `src/ui_tests.rs:11989` |
| `wros_workflow_handoff_four_size_actual_original_reopen_and_context_resume` | `src/ui_tests.rs:12307` |
| `wros_workflow_starter_refuses_unknown_or_concurrently_changed_layout_before_creating_sources` | `src/ui_tests.rs:12512` |
| `wros_workflow_starters_populate_real_original_panes_without_replacing_existing_prose` | `src/ui_tests.rs:12482` |
| `wros_workflow_unknown_future_state_never_creates_scratch_sources_or_rewrites_metadata` | `src/ui_tests.rs:12181` |
| `wros_workflow_workspace_pin_picker_cancel_and_save_are_explicit` | `src/ui_tests.rs:12561` |
| the test program itself (it has no named tests) | `crates/wros-input/tests/ownership.rs` |
