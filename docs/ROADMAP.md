# WrOS roadmap and RC routine

Planning baseline: origin/development at 6300401d and owner decisions through 2026-12-24. At each RC start, compare against the current development head, ongoing work and the owner's latest laptop version. The detailed briefs in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md) are supporting material; where they conflict with the decisions below, this roadmap records the later conversation.

The owner approves the order. Each RC takes its row, along with confirmed carry-overs. Moving, splitting or renumbering an RC requires the owner's decision; update the tracked roadmap in the same change. A feature described here is a direction or acceptance goal, not evidence it is implemented. If a feature proves too large or depends on another RC, explain the trade-off and ask the owner before changing the schedule. Review this roadmap and the full update routine at the start of **every** RC, even if the previous RC just finished. Do not reset or retire existing data, backups or recovery keys merely because the owner currently has no Brain notes.

## At the start of every RC and update

1. Read the latest tracked roadmap, `AGENTS.md`, [release checklist](RELEASE_CHECKLIST.md), [NixOS qualification](NIXOS_QUALIFICATION.md), relevant design specs, open issues and the prior release report. Confirm the real development commit, released version and changes since this draft; distinguish shipped features from in-progress work and stale issue text.
2. Review the applicable row and its decisions with the owner, including carry-overs, scope, open questions, any hardware observations and any proposed changes. Confirm the issues the RC will take. Do not re-ask settled design choices unless evidence warrants revisiting them; clearly describe why. Preserve the owner's preference for flexible, adjustable features.
3. Run `python3 -I tools/rc-upstream-report.py` for direct upstream sources. Merge only clean, behavior-preserving upstream changes; for Grimoire follow `docs/UPSTREAM.md`. Report and wait for the owner on conflicts, overlapping local changes or writer-visible changes, including keys, saving, formats, sync, lock and updates.
4. Run `python3 -I tools/rc-nixpkgs-report.py` in NixOS-WSL. Keep crates Grimoire locks at its versions until Grimoire 0.10.1 is merged in RC37. From then on, bring every library to its newest compatible version. Major versions move one at a time, and libraries that write saved data move only with a test that old data still opens. Identify what would move on the existing NixOS branch, required pins and reasons. The owner decides any branch move. Review license and release-note changes as appropriate.
5. Confirm the version actually on the owner's laptop and cut the update from that version. Plan and verify the route from every version that laptops run, including boot, data preservation, update failure, recovery and Go back. Review update size, bandwidth, disk space and signature validity.
6. Open or update the standing pull request from `development` to `main`; keep review on push enabled for CodeRabbit. Follow the coordinator, worktree and test-concurrency rules in the current `AGENTS.md`. The roadmap does not authorize publication or bypass review.
7. For each task, provide a bounded brief: user outcome, settled decisions, files, exclusions, failure behavior, terminal and graphical flows, tests and exact evidence. Do research and real-size mock-ups first where specified. Report assumptions and obtain the owner's product decisions where genuinely unresolved.

## During every change

- Explain what changes for a writer and update affected in-app help, tutorial, changelog, README, printable keyboard reference and update/hardware documentation in the same change where applicable. Keep accessible keyboard and mouse flows.
- Preserve the terminal version: exercise real terminal-only behavior, including navigation, saving and recovery, alongside graphical tests. The Spotify investigation explicitly may conclude graphical-only support is necessary. A graphical-only display does not imply terminal tests passed, nor does a terminal test prove the graphical experience.
- Keep Go back working: previous versions must boot and read newly written data under the current `AGENTS.md` rule; before the first proper release, any permitted incompatibility must be plainly identified in the changelog. The empty Brain is permission to reconsider its architecture, not blanket permission to endanger other data or bypass this rule.
- Open a pull request from the task's branch into `development` and merge it after review, CI and the VM tests it needs, as `AGENTS.md` says; use `ci/vm-*` only for VM runs. The core VM tests run again after every merge. Fix a failure, or show that the test is flaky, before the next merge. Report results, skipped checks and hardware gaps honestly. Comment on issues as fixes land; close only after release and verification. Sensitive root, lock, startup and updater work receives the line-by-line review required by `AGENTS.md`.

## Every release and update

1. Mark the RC released in the tracked roadmap as part of release. Follow the current release checklist and NixOS qualification: identify the candidate, run software and VM checks, preserve receipts and unresolved failures, build the ISO and update bundle, sign and independently verify the bundle.
2. Check supported firmware, download and site-size constraints, and offline installation as specified in the checklist. Qualify updates from every version actually in use and exercise the real Settings update path, not only a shell or VM shortcut. Verify the owner can boot, unlock, use the existing project, Go back and recover after failures; conduct the applicable physical HP Stream checks.
3. After publication, verify what the update site serves, including signatures, hashes and the live update path. Note the signature expiry (at most 30 days) and publish a new RC or re-sign before it expires. End release notes with the owner's laptop checklist.
4. Inspect before cleanup. Remove only superseded Nix builds, ISOs, VM disks, merged worktrees and eligible `ci/*` and `neon/*` branches as instructed by `AGENTS.md`; retain logs, receipts and rooted baselines. Report what was removed. Never equate an automated check with a physical-hardware pass.

## Release order

| RC | Scope | Status |
|---|---|---|
| 33 | Per-machine firmware, pixel pointer (#176), update retry/resume (#179). | Released. |
| 34 | Plymouth start, sway Wayland desk, night light, automatic brightness, startup tiles (#178), bar controls (#184), USB path hardening (#185, #187). | Released; check current issue status rather than assuming every reported problem is resolved. |
| 35 | Fixes from the RC34 laptop trial (#199, #197, #195, #201, #196, #202). | Released. |
| 36 | The EPUB reader and the PDF reader, filed in the Library; Library Drop; the Sway desk with up to four views (#190); the Brain outliner with places, relationships, types, fields, queries and search; WrOS's own lock (#200); the start screen (#194), sign-in (#193) and update downloads (#198); the Drive sync race (#204); NixOS 26.11, FSRS-7, Harper and Loro; and a bug sweep of all of it. | Released. |
| 37 | One big update: your writing kept in Brain, with a new editor on top. Also Grimoire 0.10.1, cleanup issues from RC36's review (from #268 to #286), and newer versions of everything else. | Being built as one complete draft. The owner approves the designs when it is put together, before release. |
| 38 | OCR and reflow for scanned books. | Planned. |
| Later | Bluetooth; Spotify research; phone companion; optional plugins; standalone desktop application. General audio is shelved. | Not assigned to numbered RCs. |

Deferred issue #175 (black gap at lock) requires the laptop journal. Verify whether any other issue is still open or already fixed; an issue remaining open does not prove a fix has not landed.

## RC36 — the development sprint

The owner moved RC36 to a development sprint on 2026-12-11, so it also took the PDF reader, Library and Brain outliner that had been planned for later RCs. The sections below keep their full detail; each heading notes its old RC number. They describe the goals, not only what shipped: [the changelog](../CHANGELOG.md) says what RC36 does.

**In the sprint's plan but not built.** The owner moved the first three into RC37 on 2026-12-24. The rest have no RC yet; the owner decides where each goes:

- Brain sync through Google Drive (RC37).
- The rest of [the Sway desk design](superpowers/specs/2026-12-10-rc36-sway-desk-design.md) (RC37): one shared bar, Help, the tutorial and Music as views, moving views between monitors, tabs, stacking and desks, and floating search boxes.
- The Inspector pane in Brain, which shows an item's details beside the outline (RC37).
- One recovery phrase.
- In Brain: the small-screen peek drawer, the side-by-side import table, saving an advanced query, types that extend other types, some field options, and search on the SQLite index (it searches in memory today, and #291 comes first).
- The visual pass on Brain, Library and Review.
- VM tests for the PDF reader and Library Drop.

### EPUB and the Sway-managed desk

**Carry-over fixes:** RC36 has all five (#200, #194, #193, #198, #204). They stay open until the owner has checked them on the laptop. The faster downloads do their first real run in the update from RC36 to RC37.

**EPUB:** implement the approved EPUB design after checking whether its separate design branch has landed: readable import into Commonplace and duplicate detection; reading position and bookmarks local to the laptop for RC36; page images in the graphical session with text alternatives in the console; preserve structure while ignoring publisher styling; clearly handle fixed-layout books; use source page-list or numbered chapter for citation locators and never invent page numbers. The owner can edit the citation preview. Preserve older-version access and the exact accepted filing and collision rules in the approved spec. The approved design is [the EPUB reader and side-by-side design](superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md); it shipped with PR #214. Avoid overwriting newer integration decisions.

**Sway:** RC36 is also an exploratory step toward letting Sway manage the graphical desk's windows and layout, potentially replacing Grimoire's own graphical pane management. The first two-view experience shipped under #190 and grew to four views. The exploration ([report](superpowers/specs/2026-12-10-sway-window-management-exploration.md), [bar mock-ups](mockups/rc36-bars/index.html)) covered every part of WrOS, and on 2026-12-10 the owner chose one shared WrOS bar. Keep a single coherent application state, safe saves and recovery, accessible controls, focus mode and lock behavior. An approved two-view design calls for any view on either side, 50:50/60:40/70:30 presets, side-by-side or top/bottom, mouse and keyboard resizing, swap and per-project memory. Test actual available screen space; do not promise two 80-column panes on hardware too small to display them.

Sway is graphical: retain an independent terminal layout and the same core writing, reading and navigation capabilities, with keyboard and single-view fallbacks on small screens. RC36 drops the Foot session; the text console is the fallback. Test console and graphical window behavior separately, including save, restart, compositor or app failure, modal focus, idle CPU, lock/sleep and recovery. The exploration should make later RCs easier to integrate; it does not require completing every possible window-manager feature in RC36.

### PDF reader and Library (was RC37)

- For PDFs that already contain text, offer both the original visual page and fitted/reflowed text. The graphical view should preserve useful page appearance; terminal users get readable extracted text and navigation. Explain when reflow cannot preserve columns, tables, pictures or other layout. Image-only PDFs should be identified honestly; OCR belongs to RC38.
- Store notes and highlights in Brain, linked to the source book and its page. Automatically capture available book and page details and let the writer edit them. Preserve original PDF bytes; define robust anchors that survive reopening and renaming and show when a reference can no longer be resolved. Coordinate with Brain's existing capabilities and the Brain outliner's future model.
- Review imports before adding them. Read available PDF metadata and look for likely matches to prefill title, author and other details; show uncertainty and let the writer correct them. Decide a safe, explicit behavior for missing metadata, unavailable network, duplicates, multiple matches and collisions. Research which lookup sources and permissions are appropriate; do not promise automatic identification of every book.
- Complete the Library/Drive drop folder, metadata editing and readable renaming for remaining media, respecting RC36's EPUB decisions. Keep references stable through corrected metadata and moves, retain originals and handle interrupted imports and offline files. Test graphical and terminal workflows, page navigation, source links, recovery and laptop resource use.

### Brain and its visual design (was RC38)

Brain is an adjustable outliner and connected knowledge system inspired by Tana and Logseq DB. The writer can keep the view clean or reveal more information and save preferences. Produce real-size mock-ups first for Brain, Library and Review, including terminal sizes and Write + Brain; obtain the owner's visual choices. Day themes remain proposed and need review for contrast and consistency.

- Notes, pages, sources, highlights and other items should connect flexibly. Quick simple links are the common easy path; support named relationships, direction, backlinks and more than one relationship between items. Design for optional relationship details and links among different kinds of item. Do not turn every mention into an asserted relationship; show missing or recoverable targets instead of silently erasing links.
- Support user-defined types and reusable fields. An item can have multiple types; more specific types may extend others and inherit fields. Tags and subtags are useful independently of whether one type inherits from another. Define how field name collisions and multiple types are resolved without silently discarding data.
- A type can mark a field essential or optional and choose whether it is visible by default; these are separate settings. Missing essential fields mark an item incomplete but never block saving a quick note. Provide ways to find incomplete items and control reminders.
- Allow user-defined acceptable values and field kinds, including links constrained to selected item types where useful; support one or several values. Changes to types, permitted values or field kinds should preview effects, preserve existing values and flag exceptions rather than silently changing or deleting them.
- Links must survive rename and move. Plan safe behavior for deletion, recovery, export, conflicts and changes from different devices. Provide usable keyboard and terminal operations in addition to graphical views. Determine which complex relationship details can be delivered in this RC without silently changing the agreed schedule.

**Decided for the sprint (owner, 2026-12-11):** no storage benchmark. Blocks are the basic unit. The same editable item can sit in more than one outline from the start. Saved searches get a full query language: filters, connections, recursive paths and custom rules. Loro stays the authoritative store. Searches run on a SQLite index that can be rebuilt from Loro, behind one interface, so a graph engine can replace it later. Saved queries are kept in WrOS's own form, not in an engine's language. The research below informed this and stays as background.

**Storage research before choosing:** reassess the current Loro + SQLite architecture and credible alternatives, including embedded graph and local-first approaches, alone or in combination. Research current maintenance, licenses, Rust/Nix packaging, future phone support, performance on the HP Stream, searchable graph queries, offline edits and conflict recovery. Compare representative relationship-heavy workloads and failure/restart behavior fairly; report evidence and unknowns before recommending a choice. The owner currently has no Brain notes, so migrating those notes is not a deciding constraint. Preserve unrelated data and review shipped-release, rollback and backup requirements. The detailed research prompt is in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md).

### Brain sync and recovery (was RC39)

Sync projects, Brain notes, outliner, cards, connections, highlights, source metadata and associated media through Google Drive, supporting offline work, reconnection and recovery on another device. Prefer automatic sync of written material and metadata with selective per-device download of books and other media. Notes, cards and highlights must remain usable when the original file is not downloaded; show when opening it needs a download. Investigate and test this with the desktop app and phone companion. If it cannot be made reliable without breaking those items, show the evidence and fall back to syncing everything, as the owner has accepted. Design and test concurrent edits, interrupted uploads, duplicate or missing remote files, long-offline devices, corruption and storage limits; surface recoverable conflicts instead of silently losing data.

Replace the separate backup-key experience with one recovery phrase, subject to a proven migration and restore. The owner wants an option to keep a clearly named copy in Google Drive so the phrase can be recovered by signing in there. Explain that access to the Drive copy can grant access to the encrypted backup, and offer a separately saved or printed copy in case the account is unavailable. Define precisely which backups and data the phrase unlocks, storage permissions, download/recovery, loss, rotation, revocation, existing-key transition and older-version behavior. Independently restore and verify before retiring any old key or data. The owner's preference for a Drive copy is settled; implementation details and tested security properties are not.

## RC37 — one big update

The owner decided on 2026-12-23 that RC37 is one big update, shipped together rather than in pieces. One draft covers every part: the Grimoire merge, storage, the sway desk, the editor, history and sync, RC36 leftovers, and docs. It is then put together, reviewed by CodeRabbit in large pull requests, and tried by the owner. RC37 stays on one laptop until a release has proved healthy.

**Decided (owner, 2026-12-23):**

- **Writing moves into Brain**, with a new editor on top. Editor features: Typst source, distraction-free writing, page editing and page view, live preview, references and citations, side-by-side preview, bigger headings and pictures, and new shapes such as poetry and non-fiction (#163).
- **Grimoire 0.10.1** is merged, and is probably the last merge from Grimoire. About 90 files conflict, including saving, sync, history and recovery, so those parts are reviewed line by line.
- **Newer versions of everything.** Once 0.10.1 is in, WrOS stops holding libraries at Grimoire's versions. Small updates go in together and major jumps one at a time.
- **The review issues** #268 to #286 are in RC37's scope, apart from those listed under Later.
- **The drop shadow** on menus and panels goes.
- **RC36 need not read what RC37 writes.** It must still start after going back, as for every release. The changelog must say plainly what it cannot read, and the Go back check in the [release checklist](RELEASE_CHECKLIST.md) needs rewording.

**Decided (owner, 2026-12-24):**

- **Storage.** Each project becomes one book in Brain, with chapters as Typst text. It keeps scenes as named parts, and notes, characters and places. Each has a plain copy.
- **Conversion.** Each project is converted once, on one laptop. The old folder stays until the owner deletes it.
- **Editor.** Full typing on the page, and formatting that shows as you type. It opens in clean text.
- **New project types,** in this order: articles, non-fiction, poetry, memoir.
- **From Grimoire:** the welcome screen, new project box and redesigned boxes, in WrOS's look.
- **The rest of [the Sway desk design](superpowers/specs/2026-12-10-rc36-sway-desk-design.md):** one shared bar, Help, the tutorial and Music as views, several monitors, tabs, stacking and desks, and floating search boxes.
- **Brain sync through Google Drive.** WrOS doesn't encrypt the Drive copy for now. Encryption, or a better way to sync, may come later.
- **Removed:** the DRM and OpenGL renderers (#270). The Wayland desk and the console stay.

**Later, not in RC37:** #269, #283 and the rest of #268; better syncing while two devices are online; one recovery phrase; and the other unbuilt Brain items listed under RC36.

**Also carried from RC36:** the EPUB points left in #234, the PDF point left in #246, and anything the owner finds while using RC36.

**The editor:** design three switchable ways to work on the same document: (1) a capable Typst source editor, (2) distraction-free, pageless and line-free text, and (3) an editable page-centered WYSIWYG view with formatting controls comparable in intent to a word processor. Also support page preview and side-by-side where useful. Changes in the visual editor should update underlying Typst. Preserve source and constructs a visual mode cannot yet represent; disclose limitations rather than losing formatting. Source editing and a useful distraction-free view remain available in the terminal. Research how all three modes retain cursor, undo, file safety, formatting and layout.

## RC38 — scanned books

Offer OCR to make image-only pages searchable and readable as fitted text, while retaining the original pages. The writer can change the default between asking first and automatic processing, and choose per book; start with ask first. Show language choices, progress and resource use; support cancellation and, if feasible, pause/resume. Keep text connected to the original book and page, make uncertainty visible, and preserve notes and highlights in Brain. Assess columns, tables, images and imperfect scans, and make limitations clear. Test processing, errors, offline operation, terminal reading, storage and battery/CPU impact on the HP Stream.

## Later — Bluetooth, Spotify, phone, plugins and desktop app

**Bluetooth (#172):** offer a simple flow to find, pair, connect, disconnect and remove devices, with advanced controls available. Remember whether Bluetooth was on or off across restart. Research automatic reconnection, audio fallback, headset and keyboard support, hardware firmware and recovery; test on actual hardware. Terminal controls remain usable.

**Spotify (#170, #122):** research ways to avoid requiring every user to create a developer key. Compare a shared approved WrOS app and normal sign-in, Spotify Soloist's per-user key and update restrictions, official graphical player/browser, phone-to-laptop audio, and current unofficial-client compatibility. Distinguish account authorization, browsing/control and actual laptop playback. Investigate secure phone-assisted login and its callback; confirm current Spotify terms, approvals and distribution constraints. A graphical-only Spotify experience is acceptable if no reliable terminal option exists. Follow the detailed research prompt in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md).

**Phone:** primarily a companion for reading and quick Brain notes, with support for future calendar and task management. Manuscript writing on the phone is not a priority. Research offline capture and reading, sync, conflict recovery, accessible small-screen navigation and platform choices; do not assume a phone OS or calendar service. Calendar and tasks are desired future features, not yet assigned an RC.


**Optional plugin system:** Support both optional WrOS extensions and separately installable third-party plugins; see [plugin design](PLUGIN_VISION.md). Design a way to install, enable, disable, update and remove optional plugins without making any plugin essential to starting, writing, reading, updating or recovering WrOS. Keep the base system useful when plugins are absent, fail or are disabled; preserve plugin-created data on disable/removal unless the owner explicitly chooses otherwise. Research existing maintained plugin systems before building a new one, including isolation and permissions, version compatibility, discovery, safe updates, backup/restore, resource limits and crash handling. Define how plugins may integrate with Brain, Study/Review, audio and the interface without bypassing the app's data ownership or recovery rules. Provide keyboard and terminal access to plugin management; evaluate each plugin's own terminal and graphical needs honestly. Decide installation sources, trust model, permissions, developer interface, scheduling and supported devices with the owner before implementation. Neither plugin below is a prerequisite for WrOS or for core Brain functionality.

- **Hanzi Mastery:** Investigate an optional WrOS equivalent of the owner's [RemNote Hanzi Mastery plugin](https://github.com/j5cfk7qm49-web/hanzi-mastery), using its current README and code as the source of truth. Preserve its traditional-first writing and independent stroke recall, handwriting practice and grading, vocabulary and character study, pinyin/meaning and audio, adjustable study directions, progress and course/list workflows where applicable. Design integration with Brain and WrOS's review scheduling without assuming RemNote-specific APIs or that existing RemNote history can automatically migrate. Research portable datasets, attribution/licenses, touch/stylus and keyboard access, offline use and eventual phone support; identify what the console can do and how graphical handwriting works. Confirm scope and any data import with the owner before implementing.
- **Modular synth:** Research an optional modular synthesizer experience like VCV Rack, including patchable modules, virtual cables, audio and controls. Compare using a maintained existing engine or application with integration against building new components, with particular attention to licensing, packaging, offline operation, patch save/load, audio device support, latency and HP Stream resource limits. Prototype the interface and assess keyboard/terminal controls separately from graphical patching. This is a desired optional plugin, not a decision to implement general audio features now, adopt VCV Rack itself, or require a synth for core WrOS.


**Standalone desktop application:** See [desktop application vision](DESKTOP_APP_VISION.md) for experience options and open decisions. Later, bring the full WrOS experience into a separate graphical application, starting on Windows and designed from the outset for eventual macOS and Linux support. It should feel like a self-contained writing OS inside an application: a Mac OS 9–inspired visual language, a contained desktop with tiling windows, coherent navigation, and enough integrated tools that a writer rarely needs to leave. Take inspiration from the era rather than assuming permission to copy Apple assets. Explore real-size mock-ups and accessible keyboard and mouse interactions with the owner before choosing the look and behavior.

The goal is full feature parity with WrOS, including writing, Brain, Library, reading, Review, Typst modes and optional plugins as they become available, with secure, reliable sync between the desktop application and WrOS. Full WrOS parity is required for the first proper desktop release. Earlier release candidates may be used for testing as features are completed; identify missing capabilities clearly. Inventory features and define equivalent behavior and exceptions on each platform; features that manage the host OS, such as system updates, lock, networking, power or Bluetooth, need appropriate host-native equivalents or clearly explained limitations rather than pretending an application controls the whole computer. Respect the user's Windows settings and avoid requiring administrator access for ordinary writing.

Research a maintained cross-platform GUI approach, licensing, packaging, accessibility, offline use and performance; assess reuse of WrOS's writing, Brain, data, sync and plugin components without making either product dependent on Sway or duplicating storage ownership. Design versioned shared formats and sync with offline edits, conflicts, backups and recovery across devices; test real interoperability and privacy. Keep the terminal version of WrOS viable and treat Windows, and later macOS/Linux desktop builds, as distinct platform targets with their own qualification. Scheduling, technology, rollout order after the initial Windows target, plugin portability and host-specific compromises remain owner decisions; this is not assigned to a numbered RC.

**General audio:** shelved for now. Ideas include local listening, audio-linked research notes, read-aloud and recording; they are not current priorities. Revisit only when the owner wants to prioritize them.
