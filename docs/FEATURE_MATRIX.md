# Feature matrix

What WrOS can do, one row for each thing a writer would recognise, and what checks it.
It covers the released version and the RC37 draft; rows that are only in the draft say so.
[NIXOS_BASE](NIXOS_BASE.md#current-release-and-base) states the current release.

**No row claims a check on a real laptop.** Those are in
[HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md).

- **Tested:** the tests and VM checks named in the row cover it. They run as
  [CI](CI.md) and [TESTING](TESTING.md) describe. The word says that a test exists and
  runs, not that it passed for the commit you are reading.
- **Implemented:** it is built, but no named test covers all of it, or it is new in the
  RC37 draft and its tests have no recorded CI run yet.
- **In progress** and **Blocked:** part of it, or none of it, works. The detail says why.

Names under *VM* are checks in `flake.nix`. Test files are under the top folder or
`crates/`. "Help 24" is the topic with that number, and a name in capitals is a page in
this folder. A row and its entry in `feature-status.json` change together, and
`tools/check-wros.py` compares them.

> **Waiting for RC37:** the rows about the project format, history and sync say what the
> released version does. They change when that work lands.

The matrix for the Debian builds and rc16 is
[in the archive](archive/FEATURE_MATRIX_RC16.md).

| Area | Capability | Status | Verification | Detail |
|---|---|---|---|---|
| Writing | Projects as ordinary folders, with parts, chapters and scenes | Tested | Tests: grimoire-core/src/project.rs, grimoire-core/src/create.rs | From Grimoire. The format is a gap here until RC37 work on it lands. Help 22 and 26 |
| Writing | Saving as you type, dated copies of each scene, and recovered words | Tested | VM: desk-session. Tests: grimoire-core/src/atomic.rs, grimoire-core/src/history.rs, grimoire-core/src/recovery.rs | From Grimoire. A killed app keeps its draft. Help 11 |
| Writing | A project whose drive or folder goes away while it is open | Implemented | Tests: grimoire-core/src/recovery/away.rs, src/ui_tests/keeping.rs | New in RC37. Words stay on the laptop until the folder is back. Help 11 |
| Writing | Formatting shown while typing | Implemented | Tests: src/page_ui_tests.rs, grimoire-core/src/editor/shown.rs | New in RC37. The signs can be shown instead. Help 03 |
| Writing | Page view: write on the chapter as it will print | Implemented | Tests: src/page_view_ui_tests.rs, wros-page/tests/helper.rs | New in RC37. Needs the graphical desk; tables and formulas open in the source. Help 03 |
| Writing | Pictures in a scene | Implemented | Tests: src/page_view_ui_tests.rs, grimoire-core/src/pictures.rs, grimoire-core/src/export/tests/pictures.rs | New in RC37. JPEG and PNG, in every export. Help 03 |
| Writing | A second document beside the first, with its own undo and selection | Tested | Tests: src/ui_tests.rs, os/tests/test_secondary_pty.py | Before rc14. F11 opens it. Help 09 |
| Writing | Focus mode | Tested | VM: desk-session. Tests: src/ui_tests.rs | From Grimoire; since rc30 it shows only the page. Help 04 |
| Writing | Find and replace in a scene and across the project | Tested | Tests: src/ui_tests.rs, grimoire-core/src/search.rs | From Grimoire. Help 07 |
| Writing | Outline of the project: move, rename, Trash and bring back | Tested | Tests: src/ui_tests.rs, grimoire-core/src/moving.rs, grimoire-core/src/rename.rs | From Grimoire. Help 02 |
| Writing | Corkboard | Implemented | Tests: src/ui_tests/cork.rs, grimoire-core/src/cork.rs | From Grimoire; new design in RC37. Help 10 |
| Writing | Notebook, TKs, names and template sheets | Tested | Tests: src/ui_tests.rs, grimoire-core/src/notes.rs, grimoire-core/src/codex.rs | From Grimoire; template sheets since rc32. Help 05 and 08 |
| Writing | Spelling in four kinds of English, with taught words | Tested | Tests: src/ui_tests.rs, grimoire-core/src/spell.rs | From Grimoire; the list of taught words since rc32. Help 06 |
| Writing | Read aloud, one scene or many, with marks to revise | Tested | Tests: src/voice.rs, src/argon_writing_ui_tests.rs, grimoire-core/src/speech.rs | WrOS brings eSpeak NG. Piper needs its program and a voice. No test listens to the sound. Help 12 |
| Writing | Welcome page and New project box | Implemented | Tests: src/ui_tests/welcome.rs, src/ui_tests/new_book.rs | New in RC37. Help 01 and 26 |
| Writing | The second view of a scene as Typst source | Implemented | Tests: src/page_ui_tests.rs, grimoire-core/src/typst_text_tests.rs | New in RC37. The same text and the same undo. Help 03 |
| Revision | Named versions, comparing drafts and restoring one passage | Tested | Tests: grimoire-core/src/milestones.rs, grimoire-core/src/revision.rs, os/tests/test_passage_restore_pty.py | Before rc14. Help 12 and 39 |
| Revision | Revision notes tied to a passage | Tested | Tests: src/review_notes_ui_tests.rs, grimoire-core/src/annotations.rs, os/tests/test_review_notes_pty.py | Before rc14. Kept beside the text, never in an export. Help 38 |
| Revision | Continuity: facts, timeline, and who knows what | Tested | Tests: src/knowledge_ui_tests.rs, grimoire-core/src/continuity.rs, os/tests/test_knowledge_pty.py | Before rc14. Only what the writer enters. Help 39 |
| Revision | Grammar checks and suggestions | Tested | Tests: src/checks_ui_tests.rs, grimoire-core/src/diagnostics/tests.rs, os/tests/test_checks_pty.py | Harper 3.2, Nabokov and proselint, all on the laptop. Off until turned on. Help 35 |
| Revision | Prose and revision dashboard, and voice profiles | Tested | Tests: src/prose_ui_tests.rs, grimoire-core/src/prose_metrics.rs, grimoire-core/src/voice_profile.rs, os/tests/test_prose_pty.py | Before rc14. It compares, and gives no score for quality. Help 37 |
| Revision | Dictionary and thesaurus, offline | Tested | Tests: src/lexicon_ui_tests.rs, grimoire-core/src/lexicon.rs, os/tests/test_lexicon_pty.py | WordNet 3.0. Help 36 |
| Exporting | Word, EPUB, Markdown and paperback files | Tested | Tests: grimoire-core/src/export.rs, os/tests/test_epub_footnotes.py, os/tests/test_docx_footnotes_render.py | EPUBCheck reads the EPUB; LibreOffice lays out the Word file, in tests only. Help 18 and 19 |
| Exporting | PDFs of the manuscript and the paperback | Implemented | Tests: grimoire-core/src/pdf.rs, grimoire-core/src/typeset.rs, tests/cli_pdf.rs | New in RC37: Typst, which WrOS brings, makes them. RC36 needs LibreOffice, which WrOS does not include. Help 18 and 19 |
| Exporting | Essays in MLA 9, with a Works Cited list | Tested | VM: mla-paper. Tests: grimoire-core/src/citations/mla.rs, grimoire-core/src/export/mla.rs, os/tests/test_mla_export.py | Word and PDF. Since rc24. Help 18 |
| Exporting | Footnotes: write, find, read beside the text, and print | Tested | Tests: src/footnote_insert_ui_tests.rs, src/footnote_navigator_ui_tests.rs, src/footnote_context_ui_tests.rs, grimoire-core/src/footnotes.rs | Before rc14. At the foot of the page in Word and PDF, linked in EPUB. Help 18 and 19 |
| Exporting | A review of what an export would leave wrong | Tested | Tests: grimoire-core/src/preflight.rs, os/tests/test_export_preflight_pty.py | TKs, links, pictures, notes left open. It does not judge the finished pages. Help 18 |
| Progress | Goals, a day to be done by, and progress by week | Implemented | Tests: src/ui_tests.rs, grimoire-core/src/submission.rs, grimoire-core/src/days.rs | From Grimoire; the date is new in RC37. Help 13 |
| Progress | Words written and cut, time at work, and sprints | Tested | Tests: grimoire-core/src/accounting.rs, grimoire-core/src/measure.rs, grimoire-core/src/productivity.rs, os/tests/test_productivity_pty.py | Before rc14. It records what it saw; missing time stays missing. Help 33 |
| Progress | A 50,000-word month with rest days | Tested | Tests: grimoire-core/src/productivity.rs, src/ui_tests.rs | Before rc14. Help 33 |
| Progress | Daily challenges | Tested | Tests: grimoire-core/src/challenges.rs, src/ui_tests.rs | Thirty of WrOS’s own. Help 33 |
| Progress | Story Spark: plots and exercises | Tested | Tests: grimoire-core/src/spark_tests.rs, src/spark_ui_tests.rs, os/tests/test_spark_corpus.py | 1,047 plots and 84 exercises, written with AI help for WrOS. Offline. Help 34 |
| Progress | Pomodoro | Tested | Tests: src/ui_tests.rs, src/chime.rs | From Grimoire. Help 14 |
| Notes | Pins | Tested | Tests: src/pins_ui_tests.rs, grimoire-core/src/pins.rs, os/tests/test_pins_pty.py | Before rc14. A pin points at a note and never copies it. Help 29 |
| Notes | Journal | Tested | Tests: grimoire-core/src/journal.rs, os/tests/test_journal_pty.py | Before rc14. Help 30 |
| Notes | Scratchpad and handoff note | Tested | Tests: grimoire-core/src/workflow.rs, os/tests/test_workflow_pty.py | Before rc14. Help 31 and 32 |
| Notes | Workspaces: five saved ways to lay out a project | Tested | Tests: grimoire-core/src/workspaces.rs, src/ui_tests.rs | Before rc14. Help 28 |
| Commonplace | Outline: pages, nested notes, tags, links and backlinks | Tested | Tests: src/app/outline.rs, grimoire-brain/tests/bounded_store.rs, grimoire-brain/tests/graph_outline.rs, grimoire-brain/tests/recovery.rs | Since rc25. Help 43 |
| Commonplace | One note in several places | Tested | Tests: src/outline_placement_ui_tests.rs, grimoire-brain/tests/graph_items.rs | Since rc36. Help 43 |
| Commonplace | Connections, types, fields and saved questions | Tested | Tests: src/outline_connection_ui_tests.rs, src/outline_inspector_ui_tests.rs, grimoire-brain/tests/graph_edges.rs, grimoire-brain/tests/graph_fields.rs, grimoire-brain/tests/graph_query.rs | Since rc36. Help 44 |
| Commonplace | Changes from two laptops, joined or shown side by side | In progress | Tests: grimoire-brain/tests/convergence.rs | The store can join two copies. There is no sync for Commonplace yet; see ROADMAP |
| Commonplace | Markdown copies, Markdown export and whole-library bundle | Tested | Tests: src/outline_markdown_export_ui_tests.rs, src/outline_bundle_ui_tests.rs, grimoire-brain/tests/graph_markdown.rs, grimoire-brain/tests/bounded_bundle.rs | Copies since rc25, exports since rc36. Help 43 |
| Commonplace | Encrypted backup of Commonplace | Tested | VM: brain-backup. Tests: os/tests/test_native_brain_backup.py | Since rc25. Help 20 |
| Commonplace | Study cards | Tested | Tests: src/study_ui_tests.rs, grimoire-brain/tests/bounded_study.rs, grimoire-brain/tests/review.rs | Since rc26; FSRS-7 since rc36. Help 43 |
| Reading | EPUB reader, with search, bookmarks, pictures and quotes | Tested | VM: epub-reader. Tests: src/ui_tests/epub_capture.rs, grimoire-core/src/epub/reading.rs, grimoire-core/src/epub/hostile_tests.rs, tests/epub_pictures.rs | Since rc36. Books without DRM. Help 40 |
| Reading | PDF reader, original pages and fitted text | Tested | Tests: src/ui_tests/pdf.rs, tests/pdf_reader.rs, src/pdf_reader/worker.rs | Since rc36. No VM check yet. Help 42 |
| Reading | Highlights and notes from books, kept in Commonplace | Tested | Tests: src/ui_tests/pdf_capture.rs, grimoire-brain/tests/epub_capture.rs, grimoire-brain/tests/pdf_capture.rs | Since rc36. Help 40 and 42 |
| Reading | Library of works and editions | Tested | Tests: grimoire-brain/tests/library.rs, grimoire-core/src/sources/library.rs, src/ui_tests.rs | Since rc27. BibLaTeX and CSL-JSON come in. The keys are in help 24 |
| Reading | Library Drop: a folder whose books are filed | Tested | Tests: src/app/overlays/import/inbox.rs, os/tests/test_library_drop.py | Since rc36. On the laptop or on Drive. No VM check yet. Help 42 |
| Reading | Sources, page numbers and the @ picker | Tested | VM: mla-paper. Tests: grimoire-core/src/sources.rs, grimoire-core/src/citations.rs, src/app/overlays/sources/quote.rs | Since rc24. Help 18 |
| Reading | Search of Open Library and Crossref | Tested | Tests: src/catalogue/search.rs, src/catalogue/openlibrary.rs, src/catalogue/crossref.rs | Since rc29. Sends the search words; can be turned off. The tests use saved replies, never the live services. Help 18 |
| Desk | Graphical desk under sway, with the text console to fall back on | Tested | VM: wayland-session, desk-session. Tests: os/tests/test_session_launcher.py, tests/driven.rs | The default since rc34. Help 41 |
| Desk | Up to four views, remembered for each project and screen | Tested | VM: desk-session. Tests: src/desk_views_ui_tests.rs, src/app/layout.rs, src/display/desk.rs | Since rc36. Help 41 |
| Desk | Tabs, stacks, four desks and shared bars | Implemented | VM: desk-session. Tests: src/app/layout/tabs_tests.rs, src/app/layout/desks_tests.rs, src/desk_bar_ui_tests.rs | New in RC37. Help 41 |
| Desk | Views on two screens | Implemented | VM: desk-two-screens. Tests: src/app/layout/screens_tests.rs | New in RC37. Help 41 |
| Desk | Menu bar, Find anything and help, all naming the same actions | Tested | Tests: src/bar_ui_tests.rs, src/menu_map_ui_tests.rs, src/help.rs, src/palette.rs | Tests hold every menu row and key to the help. They do not reach the rows inside Settings. Help 24 and 27 |
| Desk | Shortcuts of your own | Tested | Tests: wros-sys/src/shortcuts.rs, src/ui_tests.rs | 22 actions. F10 and F11 are set to begin with. See KEYBOARD_SHORTCUTS |
| Desk | Themes, with the start, sign-in and lock screens to match | Tested | Tests: src/theme.rs, src/scenery.rs, wros-shell/src/tile_colours.rs | From Grimoire; the matching screens since rc34. Help 16 |
| Desk | Settings in six groups | Tested | Tests: src/shell_ui_tests.rs, src/menu_map_ui_tests.rs, os/tests/test_shell_pty.py | Writing, Look and keyboard, System, Backups and accounts, Updates and recovery, Music. Help 23 |
| Desk | Tutorial of 50 lessons in a practice project | Tested | Tests: grimoire-core/src/tutorial.rs, src/tutorial_ui_tests.rs | A lesson ends when the thing is really done. See TUTORIAL. Help 28 |
| Music | Music files, and playback keys | Tested | VM: media-keys. Tests: src/music/files/library.rs, wros-media-key/src/linux/tests.rs, os/tests/test_media_key.py | Help 17 |
| Music | YouTube Music | Implemented | Tests: src/music/ytmusic/mod.rs, os/tests/test_wros_ytm.py | Searches and plays without a companion app. The tests use stand-ins, never YouTube. Help 17 |
| Music | Jellyfin and Plex | Implemented | Tests: src/library.rs, src/shell_ui_tests.rs | No test plays from a real server. Help 17 |
| System | Night light, day and night temperature | Tested | VM: wayland-session, wayland-lock. Tests: src/standard_colours.rs, src/shell_ui_tests.rs | Since rc34. Real screens differ, so the laptop check covers the colour. See WARM_SCREEN. Help 23 |
| System | Automatic brightness from what is on the screen | Tested | VM: wayland-session. Tests: src/shell_ui_tests.rs | Since rc35. Help 23 |
| System | Automatic brightness from the webcam | Implemented | Tests: src/shell_ui_tests.rs | Tests cover the switch and its question. No test has a camera. Help 23 |
| System | Warm screen on the text console | Tested | Tests: os/tests/test_display_manager.py, wros-sys/src/display.rs, src/shell_ui_tests.rs | Goes back by itself after 15 seconds without Keep. Help 23 |
| System | Wi-Fi: find, join, forget | Implemented | Tests: src/wifi.rs, wros-sys/src/linux/tests.rs, tests/driven.rs | Home and open networks. No test has a radio. School and work sign-in is open. Help 28 |
| System | Sound, screen brightness, battery and storage pages | Tested | Tests: os/tests/test_sound.py, src/gauges.rs, src/battery.rs, src/shell_ui_tests.rs | Tests use stand-ins for the hardware. Help 23 |
| System | Clock and time zone | Tested | Tests: os/tests/test_clock.py, wros-sys/src/timezone.rs, src/shell_ui_tests.rs | See NATIVE_TIMEZONE. Help 28 |
| System | Keyboard layouts: QWERTY, Colemak and Colemak-DH, everywhere | Tested | VM: keyboard-preview, wayland-greeter, boot-unlock-login. Tests: os/tests/test_keyboard.py | The same layout at the disk password, sign-in and the desk. A preview goes back after 15 seconds. See COLEMAK. Help 28 |
| System | Sleep, restart and shut down after everything is saved | Tested | VM: desk-session, wayland-seams. Tests: src/shell_ui_tests.rs, wros-sys/src/linux/tests.rs, wros-greeter/src/power.rs | Waits for backup and sync, and can be cancelled. Real sleep is a laptop check. Help 28 |
| System | What closing the lid does | Tested | VM: desk-session. Tests: src/lid_ui_tests.rs | Since rc36 in its present form. Help 28 |
| System | Lock and sleep on a nearly empty battery | Implemented | Tests: src/lid_ui_tests.rs | No VM check has a battery. The help does not explain the levels yet |
| Sign-in and lock | Sign-in screen | Tested | VM: wayland-greeter. Tests: wros-greeter/src/tests.rs, os/tests/test_greeter_session.py | Under sway since rc34. If sway fails, the same sign-in opens on the console. See NATIVE_GREETER |
| Sign-in and lock | Lock on the graphical desk, by hand, when idle and before sleep | Tested | VM: wayland-lock, wayland-lock-outputs. Tests: wros-wayland/src/lock/tests.rs, os/tests/test_session_lock.py | Since rc34. A lock screen that crashes keeps the desk covered. See LOCK_AND_POWER. Help 28 |
| Sign-in and lock | Lock on the text console | Tested | VM: console-lock, console-lock-text, console-lock-vlock. Tests: os/tests/test_console_lock.py | See LOCK_AND_POWER |
| Sign-in and lock | Change your password | Tested | Tests: os/tests/test_passwd_helper.py, src/shell_ui_tests.rs | The disk password stays as it was. Not in the help yet |
| Start and install | Start screens: disk password, progress and hand-over to sign-in | Tested | VM: boot-unlock-login, boot-seams, unlock-waits. Tests: os/tests/test_boot_unlock.py | Plymouth since rc34. A text start is in the boot menu. Help 28 |
| Start and install | Start screens without Plymouth | Tested | VM: start-frames. Tests: wros-boot/src/splash.rs, wros-boot/tests/unlock_pty.rs | Used when Plymouth is turned off |
| Start and install | Trying WrOS from a USB stick | Tested | VM: wayland-live, live-session. Tests: os/tests/test_nixos_installer.py | See LIVE_SESSION. Help 28 |
| Start and install | Installing offline onto an encrypted disk | Tested | VM: install-encrypted, wayland-live. Tests: os/tests/test_nixos_install_core.py, wros-installer/src/tests.rs, os/tests/test_installer_pty.py | A changed or busy disk is refused. See NATIVE_INSTALLER |
| Start and install | Repair from the stick or from the boot menu | Tested | VM: live-rescue, recovery-menu. Tests: os/tests/test_recovery_menu.py | See RC_RESCUE. Help 28 |
| Start and install | Firmware for this laptop, and for a new device | Tested | VM: firmware-set, firmware-stick-mountless. Tests: os/tests/test_wros_firmware.py | Since rc33. The checks firmware-sets and firmware-lists-current read the packages. Real devices are laptop checks. Help 28 |
| Start and install | Secure Boot, and starting an installed system in legacy BIOS | Blocked | None | Not supported. The USB stick also starts in legacy BIOS |
| Updates | Signed updates, online or from a stick | Tested | VM: update-goback, thin-update. Tests: os/tests/test_nixos_update.py, wros-sys/src/update_tests.rs, src/shell_ui_tests.rs | Only what changed is downloaded, and a broken download goes on where it stopped. See NIXOS_UPDATES. Help 28 |
| Updates | Go back to the version before | Tested | VM: update-goback, firmware-set. Tests: os/tests/test_nixos_update.py | One earlier version is kept. Help 28 |
| Updates | An update that fails leaves the current version running | Tested | VM: update-apply-fails. Tests: os/tests/test_nixos_update.py | Since rc34. Help 28 |
| Backup and sync | Encrypted backups to a drive or Google Drive, and restoring | Tested | Tests: os/tests/test_backup.py, src/backup_ui_tests.rs, src/backup_service.rs | The tests use a folder in place of Drive. See NATIVE_BACKUP. Help 20 |
| Backup and sync | Google Drive sync of a project | Tested | VM: import-book. Tests: os/tests/test_sync.py, grimoire-core/tests/sync_conflicts.rs, src/sync_service.rs | As in RC36. This row waits for RC37 work on sync. See SYNC_AND_BACKUP. Help 20 |
| Backup and sync | History of a project and writing sessions | Tested | VM: book-timeline. Tests: grimoire-core/src/timeline/bundles.rs, grimoire-core/src/sessions.rs, src/ui_tests/sessions.rs | As in RC36, with sessions that bring a scene back in RC37. This row waits for RC37 work on history. Help 11 and 21 |
| Backup and sync | Moving a project from the old format | Implemented | Tests: src/new_format_ui_tests.rs, grimoire-book/src/convert_tests.rs, grimoire-book/src/store_tests.rs | New in RC37 and still being written. The old folder is left as it was |
| Backup and sync | Bringing a project in from Drive, a USB stick, a folder or a draft | Tested | VM: import-book. Tests: os/tests/test_import_media.py, src/ui_tests.rs, grimoire-core/src/import.rs | Help 26 |
| Backup and sync | A copy of a project in one file | Tested | Tests: grimoire-core/src/book_copy.rs, src/ui_tests.rs | Since rc32. Help 26 |
| Backup and sync | Linking Google Drive from a phone | Implemented | Tests: os/tests/test_link.py, src/backup_ui_tests.rs | Only release builds carry the sign-in. No test signs in to Google. Help 20 |
| Everywhere | A phone or tablet | In progress | Tests: grimoire-app/src/lib.rs | A prototype for Android from Grimoire. Editing through Drive works today |
| Everywhere | Laptops with other hardware | In progress | None | The HP Stream is the one laptop WrOS is tried on. See HARDWARE_CHECKLIST |
