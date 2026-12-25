# Interactive tutorial

## Current implementation

The compiled catalog at `crates/grimoire-core/assets/wros/tutorial.json` has 50
lessons. It preserves IDs 1–45 and adds the lid choice, battery warnings,
Drive folders, paragraph merge practice and the start screen. Each lesson
completes when its action or system event occurs. [Issue #11](https://github.com/j5cfk7qm49-web/WrOS/issues/11)

Progress keeps lesson IDs this catalog does not have (a newer WrOS wrote them), so going back a version and forward again loses nothing. They are never counted, started, completed or awarded here. ID 0 is still refused.

Open Help › Interactive tutorial, or find Interactive tutorial with Ctrl-K. Arrow keys select a lesson; Enter shows its instructions and then starts the real feature; `h` opens linked searchable offline help; `s` skips; Escape returns. Completed lessons can be replayed. Progress is schema-versioned, atomically guarded and stored with the project. There is no fake Next/Done button.

Press `d` to open the safe demonstration project after saving the current project. WrOS reuses an existing marked Tutorial-N demo, or creates a new one if none exists. It never replaces an unrelated directory. Demo scenes, Markdown formatting, autosave, goals, corkboard and history use actual Grimoire code. Writing exercises cannot even be launched against an ordinary project; they require the safe demo marker. Opening or switching panes alone cannot count as a text edit. Ordinary projects are not rewritten to satisfy lessons.

```sh
grimoire wros tutorial-demo /parent/NEW-demo
grimoire /parent/NEW-demo
```

The catalog retains original IDs 1–39 and adds optional 40; a historic `SpellingOpened` completion of 26 never grants 40. Lesson 40 inserts no prose or model consent, is safe-demo-only, requires a genuine grammar edit and can be skipped without penalty.

The demo contains original short text and a deliberate spelling error. Nothing is copied from an unreviewed exercise source. To return, use Open another project…; your saved project remains an ordinary separate folder. No routine deletes a previous demo to make room for a new one.

## Coverage inventory

| # | Lesson summary | State / actual completion event |
|---|---|---|
| 1 | Opening the menu bar | Wired: the menu bar opened; boot itself separately VM-tested |
| 2 | Keyboard layout selection | Wired: helper-confirmed layout; only installed console service can verify it |
| 3 | Creating a project | Wired: a new project is created successfully |
| 4 | Writing and Markdown | Wired: actual demo editor text changes |
| 5 | Scene/chapter navigation | Wired: actual open document changes |
| 6 | Corkboard | Wired: actual corkboard overlay |
| 7 | Workspaces | Wired: chosen saved workspace applied |
| 8 | Focus mode | Wired: strict focus entered |
| 9 | Panes | Wired: actual outline toggled; independent secondary editing is lesson 13 |
| 10 | Custom shortcuts | Wired: valid alias actually saved |
| 11 | Sticky pins | Wired: an actual metadata-only reference successfully saved in the safe demo, not merely opening the picker |
| 12 | Sticky scrolling | Wired: capture a unique heading, really scroll in anchored mode, then Home successfully saves a return to that semantic anchor in the safe demo |
| 13 | Notes beside manuscript | Wired: actual SecondaryEdited event in the safe demo, via typing or paste; a picker/navigation event is insufficient |
| 14 | Writing journal | Wired: recorded demo manuscript checkpoint reviewed, then a genuinely changed original Markdown reflection successfully saved; opening/navigation alone does not complete it |
| 15 | Scratchpad | Wired: genuine original demo note saved, actual scene link and successful independent promotion; opening/blank notes cannot complete it |
| 16 | Session handoff | Wired: genuine original intention saved/armed, then shown on a new demo App-context open; not OS/process attestation |
| 17 | Daily goals | Wired: actual saved target changes in demo |
| 18 | NaNoWriMo tracking | Wired: persist a calendar and make an actual saved rest-day choice in the safe demo |
| 19 | Sprints | Wired: actual baseline sprint starts |
| 20 | Achievements | Wired: review an actual nonempty milestone collection; an empty page is insufficient |
| 21 | Daily challenges | Wired: accepted, persisted measured completion after genuine demo manuscript work; subjective self-report is insufficient |
| 22 | Story Spark plot | Wired: real plot-only result publication to an original saved Markdown note; generation/ready-source retries alone are insufficient |
| 23 | Random writing challenge | Wired: independently usable exercise-only generation and successfully persisted exact favorite |
| 24 | Combined roulette | Wired: compatible combined ancestor chain proves independent plot/exercise + joint rerolls, retained favorite and newly ready independent experimental scene; animation optional |
| 25 | Dictionary/thesaurus | Wired: review a real installed WordNet sense; opening/querying alone is insufficient |
| 26 | Grammar/spelling | Historic baseline spelling event retained unchanged; it is not reinterpreted as Harper completion; see additional 40 |
| 27 | Hemingway-style analysis | Wired: review actual current-source native statistics; unavailable/empty work cannot complete it |
| 28 | Nabokov | Wired: separate single-run model permission and review of an actual returned finding; permission or denial alone is insufficient |
| 29 | Proselint | Wired: review a real pinned-engine finding and its queue provenance |
| 30 | Author voice | Wired: actual sufficient-material baseline comparison; preparing/saving/selecting alone is insufficient |
| 31 | Continuity | Wired: save explicit facts in the safe demo and review their bounded contradictions/suggestions |
| 32 | Inline revision notes | Wired: safe-demo creation, original edit and explicit changed-anchor save; opening, cancelling, resolving or saving the same anchor cannot complete it |
| 33 | Draft comparisons | Wired history view and durable milestone/variant workflow; creating a real snapshot or opening its comparison observes the existing event; optional guarded passage restore is explained without changing historic credit |
| 34 | Footnotes | Wired: actual Word manuscript with page notes followed by successful matching nonempty PDF in the safe demo; viewing, Word alone, starting conversion and failures cannot complete it |
| 35 | Export | Wired: real nonempty Markdown export in safe demo; canceled, failed and ordinary-project attempts cannot complete the lesson; manuscript PDF/DOCX notes use the separate lesson 34 event |
| 36 | Backing up and a test restore | Wired: a restore that finished, into a new folder (with or without the backup's settings); a failed restore, a backup alone or opening Backups is insufficient |
| 37 | Reading your project on your phone | Wired: a sync run that reported `synced`; a sync stopped for deletions (`confirm`) or `offline` is insufficient |
| 38 | Wi-Fi/system settings | Wired: actual settings screen; hardware changes separately verified |
| 39 | Recovery/troubleshooting | Wired: actual offline recovery manual, which now also explains the Esc recovery menu at boot; not a destructive crash simulation |
| 40 | Optional local grammar: guarded review (supplemental) | Wired: explicit model permission, real completed grammar finding and actual current original-demo manuscript replacement; opening/navigation alone insufficient |
| 41 | Linking Google Drive with your phone | Wired: phone linking finished with Drive connected; a helper reply without a connection is insufficient |
| 42 | Night light and Warm screen | Wired: a previewed warmth the writer chose to keep; a cancelled or timed-out preview is insufficient |
| 43 | Going back a version | Wired: the Go back screen reached with a kept previous version; nothing is staged, and staying is the default row |
| 44 | Finding Wi-Fi networks | Wired: a finished Wi-Fi scan; opening the page is insufficient |
| 45 | Locking and sleep | Wired: the graphical or the console lock handed the session back after the password; the lock never reads the project's keyboard input |
| 46 | Choosing what the lid does | A lid choice was written to settings |
| 47 | Battery warnings | A new warning appeared during discharge |
| 48 | Finding files on Google Drive | A folder listing finished while Your Drive files was open |
| 49 | Practising a paragraph merge | The real merge panel assembled the chosen sample paragraphs in a safe demo |
| 50 | Using the start screen | The helper saved the chosen start screen. The boot VM checks the Esc fallback separately |

Lesson 35 requires a real, nonempty Markdown artifact under the safe demo's exports directory, not merely opening the export dialog, choosing formats, or reaching a TK warning. Async PDF work does not count as completed Markdown export. Its event does not claim rich-format page footnotes or successful PDF generation.

Lesson 35 also points to the export dialog's `p` source review. Viewing that
snapshot does not complete the lesson; the existing real Markdown export event
remains required. Unified preflight checks footnotes, editorial markers, links,
assets, unclosed private notes, continuity and revision notes. It does not
validate rendered pages or fetch external resources.

Lesson 14 uses real saved manuscript observations, not fabricated session metrics: save a sentence in the demo manuscript, open Writing journal, Tab after reviewing facts, explicitly edit the original reflection and save genuine prose. Gross/active-time accounting is not claimed. A note-only save or reading the page cannot complete it.

The newly created demo ships a Pin Practice note with a unique The Courtyard heading and enough source rows to actually scroll. Lessons 11/12 use it directly, without asking the user to manufacture a heading first; another source with a unique ATX heading also works. It does not rewrite a real manuscript or silently manufacture completion. Missing/ambiguous anchors and failed metadata saves cannot complete it.

## Colemak and accessibility

Instructions use arrows, Enter/Escape and function keys for physical-layout-independent discovery. Aliases use logical letters after OS translation. The layout lesson opens the real safe preview, not an application remapping game. All 50 catalog lessons have completion events. Lessons that need unavailable system services explain the limitation; writing exercises remain gated to the safe demo.

## Tests and continuation rule

Core tests verify all 50 IDs, rejection of unknown lessons, event matching, safe-demo gating, skip/replay, persisted progress and exclusive new-demo creation. A TUI sweep launches every lesson through the real tutorial menu at 80×24 and 136×42 in a fresh safe demo with a simulated system backend. It checks that the instructions give way to the feature. Spelling and history return to the editor when their operation has no view to open. This sweep does not replace hardware, account or feature-specific completion checks.

TUI pin tests verify actual source selection/save and anchored scroll-and-return for lessons 11/12; opening a page or pressing Home without prior anchored scrolling is insufficient. TUI tests type/paste through the actual secondary routing/editor and validate persisted lesson 13 completion and replay, reject real-project exercise launch, and prove open/navigation alone cannot complete it. Core tests and retained baseline lessons verify event matching, help topics and required sizes. Add new completion evidence and safe-demo tasks in the same change that implements each future feature.

Lessons 15/16 exercise the original-source workflows described in [WORKFLOW](archive/WORKFLOW.md). Lesson 16's event verifies a new App context with the saved source, not a measured reboot or process identity; separate compiled-app PTYs perform actual quit/restart and edit/undo the loaded original. Blank/failed/paste-only navigation and ordinary projects cannot manufacture completion.

Earlier milestones added exercises 18/20/21 with controller tests for completion and noncompletion, then 22–24. Their historical counts (24 event-capable lessons in M5 and 27 in M6) describe those earlier catalogs. The current 50-lesson catalog and its completion conditions are listed above. Lessons 17/19 retain baseline goals/sprints. See [DAILY_CHALLENGES](archive/DAILY_CHALLENGES.md) for the precise observed/source-word measurement policy and restart limits.

M6 lessons 22–24 have real source/reference postconditions, ordinary-project gating and completion/noncompletion tests in `src/spark_ui_tests.rs`. Lesson 24 reads the persisted ancestor chain, not a presentation-only spin count. A previously ready source retry is not a new save/scene publication. All content is optional and offline; these tutorial events are not evidence that a person performed a creative exercise. See [STORY_SPARK](archive/STORY_SPARK.md).
