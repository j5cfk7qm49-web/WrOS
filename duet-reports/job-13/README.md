DUET REPORT 13

# A plan for `App` (#271)

A report only. No code was changed. Everything here is about `claude/rc37-draft` at 3b142488 and the Grimoire version merged into it, 0.10.1 (9097d29).

**My pick:** don't start with the fields. Start with whole functions and tests, because that's where the merge conflicts are. First move WrOS's tests out of `src/ui_tests.rs` (job 12 does this), then WrOS's own functions out of the shared files. Gather the loose `App` fields after that, one small group at a time. Move the desk's layout into its own crate last. All of it waits until RC37 is on `development`.

## In short

- `App` has 159 fields. 87 are Grimoire's and 72 are WrOS's.
- Only 49 of the 72 are loose. 17 are already one field per feature (`deck`, `commonplace`, `pair` and so on), and 6 are left over from an older Grimoire.
- `App`'s fields cause few of the conflicts. I replayed the Grimoire 0.10.1 merge: `src/app.rs` had 75 conflicts, and 12 of them were in the list of fields or where the fields get their first values.
- Gathering the loose fields first would have taken those 75 to 72. It makes `App` easier to read and to work on, but it doesn't make merges much easier.
- I tried three of the moves on throwaway copies, to see what they cost. The numbers are below.

## Which fields are whose

The names were compared with `pub struct App` in Grimoire 0.10.1. "Uses" counts the places that read or change the field.

| Group | Fields | Uses in shared files, WrOS files, tests | Where I'd put them |
| --- | --- | --: | --- |
| Already a group of its own (17) | `productivity`, `spark`, `checks`, `lexicon`, `prose_dashboard`, `continuity`, `milestones`, `review_notes`, `deck`, `pins`, `journal`, `workflow`, `views`, `desk_view`, `box_views`, `pair`, `commonplace` | 265, 3,704, 1,861 | Stay where they are. `desk_view` and `pair` go with the desk |
| Where things were drawn, for the mouse (12) | `music_row_hits`, `widget_hits`, `widget_panel`, `progress_hit`, `settings_area`, `settings_hits`, `bar_hits`, `strip_hits`, `path_hits`, `merge_panes`, `cork_room`, `box_hits` | 31, 20, 37 | `DrawnAt`, in `src/app/overlays/bar/` |
| The bars and menus (8) | `bar_last`, `bar_pointer`, `console_bar_cue`, `alt_menus`, `bars_apart`, `pins_were_here`, `clicked`, `marquee` | 17, 21, 19 | `Bars`, in `src/app/overlays/bar/` |
| What the screen can show (3) | `linux_console`, `tile_glyphs`, `wros_music` | 20, 29, 27 | `Screen`, beside `Deck` in `src/app/wros.rs` |
| How the page looks (9) | `source`, `formatting`, `headings`, `big_letters`, `text_pictures`, `outline_beside`, `cite_names`, `page_view`, `manual_scroll` | 22, 139, 11 | `PageLook`, in `src/app/page.rs` |
| The book file and its upkeep (13) | `timeline`, `book_file`, `moving`, `forgetting`, `names_checked`, `names_held`, `names_waiting`, `held_merges`, `asked_about`, `footnote_export_pending`, `shelf_cache`, `import_media`, `challenge_days_checked` | 55, 118, 21 | `BookKeeping`, in `src/book_file.rs` or a new file beside it |
| WrOS settings (4) | `catalogue_on`, `catalogue_fetch`, `pomodoro_chime`, `music_row` | 20, 11, 15 | `Choices`, beside `Deck` |
| Left over from an older Grimoire (6) | `create_hits`, `view_hits`, `user_dict`, `about_link`, `about_game_link`, `state_file` | 23, 2, 10 | See step 5 |

**Grimoire's (87):** `project`, `visible`, `parents`, `sel`, `tree_scroll`, `tree_seen`, `open`, `editor`, `focus`, `caret`, `baseline`, `baseline_date`, `msg`, `quit`, `edit_width`, `edit_height`, `pomo`, `pane_mode`, `music`, `viz`, `player_fetched`, `frame`, `super_keys`, `scene_visible`, `rect_tree`, `rect_editor`, `rect_scene`, `theme`, `overlay`, `last_edit`, `unsaved_since`, `save_state`, `last_attempt`, `pre_snapshotted`, `unkept`, `no_history`, `away`, `stuck_on`, `undo_stash`, `tree_undo`, `tree_redo`, `find_opts`, `replace_undoable`, `replace_redoable`, `spell_on`, `spell_lang`, `icons_on`, `speller`, `speller_rx`, `tree_drag`, `screen`, `codex_index`, `codex`, `rect_codex`, `beside`, `rect_beside`, `focus_mode`, `line_width`, `typewriter`, `rect_prose`, `side_room`, `last_caret`, `last_resume`, `sessions_on`, `pdf_job`, `office`, `echo_on`, `sprint`, `last_disk_check`, `tree_stale`, `cloud`, `history_in_book`, `reload_failed`, `help_fit`, `last_opened`, `openers`, `background`, `reading`, `cork_back`, `sessions_back`, `reads`, `book_find`, `from_sheet`, `books_home`, `last_click`, `clip`, `day_noted`.

Four of these have a different type in WrOS: `baseline`, `stuck_on`, `openers` and `day_noted`. WrOS doesn't have 18 of Grimoire's 0.10.1 fields: `menu_led`, `said`, `last_msg`, `moved_book`, `doorway`, `music_visible`, `rect_music`, `hits`, `window`, `recovery`, `tree_fold`, `tree_held_at`, `backup_rx`, `backup_note`, `config`, `looser`, `home` and `picking`.

## Which files are whose

A file is shared when Grimoire 0.10.1 has it too, as `docs/UPSTREAM.md` says. `src/` has 58 shared files (63,271 lines) and 223 of WrOS's own (135,787 lines).

| WrOS files | Files | Lines |
| --- | --: | --: |
| `src/app/*.rs` | 30 | 26,746 |
| Tests (`*_tests.rs`, `src/ui_tests/`) | 44 | 25,349 |
| `src/app/read/` | 17 | 19,277 |
| `src/app/overlays/` | 27 | 14,903 |
| `src/*.rs` | 26 | 8,920 |
| `src/display/` | 4 | 7,804 |
| `src/catalogue/` | 8 | 6,382 |
| `src/app/shell/` | 13 | 5,448 |
| `src/app/outline/` | 9 | 5,138 |
| `src/pdf_reader/` | 5 | 4,423 |
| `src/app/wros/` | 10 | 2,934 |
| `src/app/productivity/` | 7 | 2,836 |
| `src/music/ytmusic/` | 6 | 1,722 |
| `src/page_worker/` | 3 | 1,081 |
| `src/app/layout/` | 3 | 749 |
| `src/app/continuity/` | 1 | 691 |
| `src/music/files/` | 3 | 649 |
| `src/music/mpv/` | 3 | 416 |
| `src/epub_image/` | 2 | 274 |
| `src/bin/` | 2 | 45 |
| **Together** | **223** | **135,787** |

**Shared files, all under `src/`:** `app.rs`, `app/aids.rs`, `app/click.rs`, `app/overlays/about.rs`, `app/overlays/cards.rs`, `app/overlays/command.rs`, `app/overlays/conflicts.rs`, `app/overlays/details.rs`, `app/overlays/find.rs`, `app/overlays/help.rs`, `app/overlays/kept.rs`, `app/overlays/kit.rs`, `app/overlays/line.rs`, `app/overlays/looks.rs`, `app/overlays/marks.rs`, `app/overlays/menu.rs`, `app/overlays/mod.rs`, `app/overlays/naming.rs`, `app/overlays/new_book.rs`, `app/overlays/pages.rs`, `app/overlays/player.rs`, `app/overlays/progress.rs`, `app/overlays/readers.rs`, `app/overlays/reading.rs`, `app/overlays/recover.rs`, `app/overlays/session_list.rs`, `app/overlays/shelf.rs`, `app/overlays/spelling.rs`, `app/overlays/versions.rs`, `app/overlays/welcome.rs`, `books.rs`, `help.rs`, `hint.rs`, `library.rs`, `main.rs`, `music/local.rs`, `music/mod.rs`, `music/setup.rs`, `music/spotify.rs`, `music/ytm.rs`, `palette.rs`, `scene.rs`, `scenery.rs`, `shots.rs`, `shutdown.rs`, `text.rs`, `theme.rs`, `ui.rs`, `ui_tests.rs`, `ui_tests/boxes.rs`, `ui_tests/cork.rs`, `ui_tests/keeping.rs`, `ui_tests/new_book.rs`, `ui_tests/readers.rs`, `ui_tests/welcome.rs`, `visualizer.rs`, `viz_view.rs`, `voice.rs`.

The shared files also hold WrOS code. These are whole functions that Grimoire doesn't have, found by name:

| Shared file | WrOS-only functions | Lines |
| --- | --: | --: |
| `src/ui_tests.rs` | 428 | 14,489 |
| `src/app.rs` | 60 | 2,278 |
| `src/main.rs` | 13 | 842 |
| `src/app/overlays/conflicts.rs` | 20 | 810 |
| `src/ui.rs` | 23 | 751 |
| `src/library.rs` | 21 | 703 |
| `src/app/overlays/shelf.rs` | 14 | 676 |
| `src/app/overlays/help.rs` | 5 | 519 |
| `src/shots.rs` | 5 | 432 |
| `src/music/mod.rs` | 26 | 325 |
| 21 more files | 63 | 1,599 |
| 6 files in `src/ui_tests/` | 12 | 345 |

A function that WrOS renamed counts as WrOS's own here, so check each one against Grimoire before it moves.

## Would it have helped the last merge?

I replayed the Grimoire 0.10.1 merge (f267fb8b with 9097d29) four times. Each time WrOS's side was changed first, on a copy that is not on GitHub.

| WrOS's side | Conflicts in `src/` | Lines in them | In `app.rs` | In `ui_tests.rs` |
| --- | --: | --: | --: | --: |
| As it was | 294 | 23,372 | 75 (2,664 lines) | 52 (11,122 lines) |
| Loose fields gathered into one | 291 | 23,380 | 72 (2,672 lines) | not looked at |
| WrOS-only functions out of the shared code files | 278 | 22,159 | 73 (2,446 lines) | 52 (11,122 lines) |
| WrOS-only tests out of the shared test files | 290 | 14,451 | 75 (2,664 lines) | 48 (2,201 lines) |

For the last two rows I left the functions out instead of moving them, which has the same effect on the shared files. Moving the tests shrinks the conflicts by more than a third. Most of what's left is WrOS changing lines inside Grimoire's own functions, and no move of fields or functions helps with that.

## Ways to separate them

**A. One field for everything of WrOS's.** `App` gets `wros: WrosState`, and all WrOS fields go in it. This is what #271 suggests.
- Tried with 66 fields: 6,412 edits in 143 files, and it compiles.
- For: `App` has one WrOS line.
- Against: it touches nearly every WrOS file, so it clashes with every open branch. The 17 feature fields gain nothing, because each is one line already. Every use gets longer (`app.wros.deck`).

**B. A few small groups for the loose fields only.** Six structs, as in the table above. The 17 feature fields stay.
- Tried with the loose fields in one struct: 585 edits in 67 files (15 of them shared), and it compiles without trouble over borrowing. Six groups touch the same places, in six smaller parts.
- For: each group has a name that says what it's for, and each is one small pull request.
- Against: little gain at a merge, as the replay shows.

**C. Move functions and tests, and leave the fields.** WrOS-only functions go to WrOS's own files as further `impl App` blocks. 75 WrOS files have such blocks today.
- For: the biggest gain at a merge, no change in behaviour, and `docs/UPSTREAM.md` already allows it.
- Against: `App` itself stays as long as it is.

**My pick is C, then B.** I'd leave A.

## The steps

Every step starts after RC37 is on `development`. Each leaves the app working and can be undone by reverting one pull request. Run the four usual checks each time, and compare the number of tests before and after.

| Step | What | Size | Risk |
| --- | --- | --- | --- |
| 1 | WrOS tests out of `src/ui_tests.rs` and its folder (job 12, #286) | 440 functions, about 14,800 lines | **Low.** Tests only. A test could get lost, so compare the lists of test names |
| 2 | WrOS-only functions out of the shared code files, one file per pull request: `ui.rs`, `app.rs`, `shelf.rs`, `conflicts.rs`, then the rest | 250 functions, about 8,900 lines | **Low.** The compiler finds a missed one. `app.rs` clashes with most open branches, so move it when few are open |
| 3 | The loose fields, one group per pull request: WrOS settings, the screen, the bars, where things were drawn, the page, the book file | 49 fields. 46 to 194 uses per group | **Low to medium.** First values must stay the same. The book file group is about saving, so do it last and alone |
| 4 | `DeskView`, `src/app/layout.rs` with its folder, and the arranging part of `src/display/sway.rs` into `crates/wros-desk` | About 6,600 lines, nearly half of them tests | **Medium.** The saved desk layouts must still open, so keep the names in the saved file. Run the desk VM tests |
| 5 | The six leftovers: take Grimoire's way where it has one | 6 fields, 35 uses | **Medium.** This changes how clicks are found, so it can be seen. Try every click by hand |
| 6 | `src/display/desk.rs` talks to `App` through a short list of calls | About 30 functions use `App` now | **Medium to high.** Focus, locking and closing go through here. Only worth it for a separate desktop app |

**Step 2:** the functions in `app.rs` can use `App`'s private fields from any file under `src/app/`, so nothing has to be made public there. `commit_saves_inner` (137 lines) and `replace_book_sources_inner` (88 lines) save the book. Move each of those by itself.

**Step 3:** `docs/UPSTREAM.md` line 58 says that WrOS's `App` fields stay where they are. That sentence has to change with the first group.

**Step 4:** I tried this on a copy. The three parts compile as a crate of their own, and their 71 tests pass there. They need four things from outside: the data folder, a project's id and safe file writing, all from `grimoire-core`, and one line for the log, which the app can pass in. `layout.rs` and `sway.rs` use each other (`move_divider_shares`), so they have to move together. `Command::from_key` uses the terminal's key type. I'd leave that one function in the app.

**Step 5:** `create_hits`, `view_hits`, `about_link` and `about_game_link` each remember one kind of click. Grimoire 0.10.1 has one list, `hits`, for the whole screen. WrOS's `box_hits` is the same idea for boxes only. `user_dict` is a path that Grimoire now works out from `config`, and `state_file` looks like the same case. Taking its way makes later merges easier, but it can wait for the next Grimoire merge.

**To keep it this way:** a new WrOS field goes into a group or a feature's own struct, never loose into `App`. One sentence in `docs/UPSTREAM.md` is enough.

## What I didn't check

- The trial copies of A and B were compiled with all their tests, but the tests weren't run.
- In the step 4 trial the app itself wasn't switched over to the new crate. Some methods have to be made public for that.
- "WrOS-only" is by name, as said above.
- Nothing was tried in a VM or on the laptop.

## Question for the owner

**Is a separate desktop app still the plan?** `docs/ROADMAP.md` line 41 lists it under Later. If it is, do steps 4 and 6. If not, I'd stop after step 3 and leave 5 for the next Grimoire merge.
