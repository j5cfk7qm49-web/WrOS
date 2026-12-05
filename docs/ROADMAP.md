# WrOS roadmap and RC routine

Planning baseline: origin/development at 3064103a and owner decisions through 2026-12-05. At each RC start, compare against the current development head, ongoing work and the owner's latest laptop version. The detailed briefs in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md) are supporting material; where they conflict with the decisions below, this roadmap records the later conversation.

The owner approves the order. Each RC takes its row, along with confirmed carry-overs. Moving, splitting or renumbering an RC requires the owner's decision; update the tracked roadmap in the same change. A feature described here is a direction or acceptance goal, not evidence it is implemented. If a feature proves too large or depends on another RC, explain the trade-off and ask the owner before changing the schedule. Review this roadmap and the full update routine at the start of **every** RC, even if the previous RC just finished. Do not reset or retire existing data, backups or recovery keys merely because the owner currently has no Brain notes.

## At the start of every RC and update

1. Read the latest tracked roadmap, `AGENTS.md`, [release checklist](RELEASE_CHECKLIST.md), [NixOS qualification](NIXOS_QUALIFICATION.md), relevant design specs, open issues and the prior release report. Confirm the real development commit, released version and changes since this draft; distinguish shipped features from in-progress work and stale issue text.
2. Review the applicable row and its decisions with the owner, including carry-overs, scope, open questions, any hardware observations and any proposed changes. Confirm the issues the RC will take. Do not re-ask settled design choices unless evidence warrants revisiting them; clearly describe why. Preserve the owner's preference for flexible, adjustable features.
3. Run `python3 -I tools/rc-upstream-report.py` for direct upstream sources. Merge only clean, behavior-preserving upstream changes; for Grimoire follow `docs/UPSTREAM.md`. Report and wait for the owner on conflicts, overlapping local changes or writer-visible changes, including keys, saving, formats, sync, lock and updates.
4. Run `python3 -I tools/rc-nixpkgs-report.py` in NixOS-WSL. Keep crates Grimoire locks at its versions. Identify newest compatible versions on the existing NixOS branch, required pins and reasons. The owner decides any branch move. Review license and release-note changes as appropriate.
5. Confirm the version actually on the owner's laptop and cut the update from that version. Plan and verify the route from every version that laptops run, including boot, data preservation, update failure, recovery and Go back. Review update size, bandwidth, disk space and signature validity.
6. Open or update the standing pull request from `development` to `main`; keep review on push enabled for CodeRabbit and Strix. Follow the coordinator, worktree and test-concurrency rules in the current `AGENTS.md`. The roadmap does not authorize publication or bypass review.
7. For each task, provide a bounded brief: user outcome, settled decisions, files, exclusions, failure behavior, terminal and graphical flows, tests and exact evidence. Do research and real-size mock-ups first where specified. Report assumptions and obtain the owner's product decisions where genuinely unresolved.

## During every change

- Explain what changes for a writer and update affected in-app help, tutorial, changelog, README, printable keyboard reference and update/hardware documentation in the same change where applicable. Keep accessible keyboard and mouse flows.
- Preserve the terminal version: exercise real terminal-only behavior, including navigation, saving and recovery, alongside graphical tests. The Spotify investigation explicitly may conclude graphical-only support is necessary. A graphical-only display does not imply terminal tests passed, nor does a terminal test prove the graphical experience.
- Keep Go back working: previous versions must boot and read newly written data under the current `AGENTS.md` rule; before the first proper release, any permitted incompatibility must be plainly identified in the changelog. The empty Brain is permission to reconsider its architecture, not blanket permission to endanger other data or bypass this rule.
- Review changes, then push to `development`; use `ci/vm-*` for unreviewed experiments and the current CI rules. Report results, skipped checks and hardware gaps honestly. Comment on issues as fixes land; close only after release and verification. Sensitive root, lock, startup and updater work receives the line-by-line review required by `AGENTS.md`.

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
| 36 | Carry-over fixes first, current compatible dependencies, EPUB reader, Sway tiling and broader window-management exploration. | In development; confirm candidate and scope at RC start. |
| 37 | Text-containing PDF reader, Library and Drive import/metadata/renaming. | Planned. |
| 38 | Brain outliner, relationships, fields and search; visual work on Brain, Library and Review. | Planned; research architecture and prepare mock-ups first. |
| 39 | Brain Drive sync and one recovery phrase. | Planned. |
| 40 | OCR and reflow for scanned books. | Planned. |
| Later | Typst editing and page views; Bluetooth; Spotify research; phone companion. General audio is shelved. | Not assigned to numbered RCs. |

Deferred issue #175 (black gap at lock) requires the laptop journal. Verify whether any other issue is still open or already fixed; an issue remaining open does not prove a fix has not landed.

## RC36 — fixes, EPUB and the Sway-managed desk

**Fixes first:** carry-over work includes the WrOS lock appearance (#200), startup screen (#194), sign-in appearance (#193), faster downloads and progress (#198), and the Drive sync race (#204). Confirm the latest status and laptop results. Bring compatible dependencies current, including consideration of fsrs, Harper and Loro major updates; test changed behavior and older-version compatibility.

**EPUB:** implement the approved EPUB design after checking whether its separate design branch has landed: readable import into Commonplace and duplicate detection; reading position and bookmarks local to the laptop for RC36; page images in the graphical session with text alternatives in the console; preserve structure while ignoring publisher styling; clearly handle fixed-layout books; use source page-list or numbered chapter for citation locators and never invent page numbers. The owner can edit the citation preview. Preserve older-version access and the exact accepted filing and collision rules in the approved spec. Read `rc36-work/task-epubdesign2.md` and the design in `rc36-epubdesign2` before implementation; avoid overwriting newer integration decisions.

**Sway:** RC36 is also an exploratory step toward letting Sway manage the graphical desk's windows and layout, potentially replacing Grimoire's own graphical pane management. Implement the first useful two-view experience under #190 and investigate the broader use of Sway for splits, resizing, swapping, focus, tabs/stacking, more views and future multiple monitors. Compare one shared WrOS bar and Swaybar with real-size prototypes; no bar choice is final. Keep a single coherent application state, safe saves and recovery, accessible controls, focus mode and lock behavior. An approved two-view design calls for any view on either side, 50:50/60:40/70:30 presets, side-by-side or top/bottom, mouse and keyboard resizing, swap and per-project memory. Test actual available screen space; do not promise two 80-column panes on hardware too small to display them.

Sway is graphical: retain an independent terminal layout and the same core writing, reading and navigation capabilities, with keyboard and single-view fallbacks on small screens. Test console, Foot and graphical window behavior separately, including save, restart, compositor or app failure, modal focus, idle CPU, lock/sleep and recovery. The exploration should make later RCs easier to integrate; it does not require completing every possible window-manager feature in RC36.

## RC37 — PDF reader and Library

- For PDFs that already contain text, offer both the original visual page and fitted/reflowed text. The graphical view should preserve useful page appearance; terminal users get readable extracted text and navigation. Explain when reflow cannot preserve columns, tables, pictures or other layout. Image-only PDFs should be identified honestly; OCR belongs to RC40.
- Store notes and highlights in Brain, linked to the source book and its page. Automatically capture available book and page details and let the writer edit them. Preserve original PDF bytes; define robust anchors that survive reopening and renaming and show when a reference can no longer be resolved. Coordinate with Brain's existing capabilities and RC38's future model.
- Review imports before adding them. Read available PDF metadata and look for likely matches to prefill title, author and other details; show uncertainty and let the writer correct them. Decide a safe, explicit behavior for missing metadata, unavailable network, duplicates, multiple matches and collisions. Research which lookup sources and permissions are appropriate; do not promise automatic identification of every book.
- Complete the Library/Drive drop folder, metadata editing and readable renaming for remaining media, respecting RC36's EPUB decisions. Keep references stable through corrected metadata and moves, retain originals and handle interrupted imports and offline files. Test graphical and terminal workflows, page navigation, source links, recovery and laptop resource use.

## RC38 — Brain and its visual design

Brain is an adjustable outliner and connected knowledge system inspired by Tana and Logseq DB. The writer can keep the view clean or reveal more information and save preferences. Produce real-size mock-ups first for Brain, Library and Review, including terminal sizes and Write + Brain; obtain the owner's visual choices. Day themes remain proposed and need review for contrast and consistency.

- Notes, pages, sources, highlights and other items should connect flexibly. Quick simple links are the common easy path; support named relationships, direction, backlinks and more than one relationship between items. Design for optional relationship details and links among different kinds of item. Do not turn every mention into an asserted relationship; show missing or recoverable targets instead of silently erasing links.
- Support user-defined types and reusable fields. An item can have multiple types; more specific types may extend others and inherit fields. Tags and subtags are useful independently of whether one type inherits from another. Define how field name collisions and multiple types are resolved without silently discarding data.
- A type can mark a field essential or optional and choose whether it is visible by default; these are separate settings. Missing essential fields mark an item incomplete but never block saving a quick note. Provide ways to find incomplete items and control reminders.
- Allow user-defined acceptable values and field kinds, including links constrained to selected item types where useful; support one or several values. Changes to types, permitted values or field kinds should preview effects, preserve existing values and flag exceptions rather than silently changing or deleting them.
- Links must survive rename and move. Plan safe behavior for deletion, recovery, export, conflicts and changes from different devices. Provide usable keyboard and terminal operations in addition to graphical views. Determine which complex relationship details can be delivered in this RC without silently changing the agreed schedule.

**Storage research before choosing:** reassess the current Loro + SQLite architecture and credible alternatives, including embedded graph and local-first approaches, alone or in combination. Research current maintenance, licenses, Rust/Nix packaging, future phone support, performance on the HP Stream, searchable graph queries, offline edits and conflict recovery. Compare representative relationship-heavy workloads and failure/restart behavior fairly; report evidence and unknowns before recommending a choice. The owner currently has no Brain notes, so migrating those notes is not a deciding constraint. Preserve unrelated data and review shipped-release, rollback and backup requirements. The detailed research prompt is in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md).

## RC39 — Brain sync and recovery

Sync Brain notes, connections, highlights and associated book files through Google Drive, supporting offline work, reconnection and recovery on another device. Design and test concurrent edits, interrupted uploads, duplicate or missing remote files, long-offline devices, corruption and storage limits; surface recoverable conflicts instead of silently losing data.

Replace the separate backup-key experience with one recovery phrase, subject to a proven migration and restore. The owner wants an option to keep a clearly named copy in Google Drive so the phrase can be recovered by signing in there. Explain that access to the Drive copy can grant access to the encrypted backup, and offer a separately saved or printed copy in case the account is unavailable. Define precisely which backups and data the phrase unlocks, storage permissions, download/recovery, loss, rotation, revocation, existing-key transition and older-version behavior. Independently restore and verify before retiring any old key or data. The owner's preference for a Drive copy is settled; implementation details and tested security properties are not.

## RC40 — scanned books

Offer OCR to make image-only pages searchable and readable as fitted text, while retaining the original pages. The writer can change the default between asking first and automatic processing, and choose per book; start with ask first. Show language choices, progress and resource use; support cancellation and, if feasible, pause/resume. Keep text connected to the original book and page, make uncertainty visible, and preserve notes and highlights in Brain. Assess columns, tables, images and imperfect scans, and make limitations clear. Test processing, errors, offline operation, terminal reading, storage and battery/CPU impact on the HP Stream.

## Later — Typst, Bluetooth, Spotify and phone

**Typst:** design three switchable ways to work on the same document: (1) a capable Typst source editor, (2) distraction-free, pageless and line-free text, and (3) an editable page-centered WYSIWYG view with formatting controls comparable in intent to a word processor. Also support page preview and side-by-side where useful. Changes in the visual editor should update underlying Typst. Preserve source and constructs a visual mode cannot yet represent; disclose limitations rather than losing formatting. Source editing and a useful distraction-free view remain available in the terminal. Research how all three modes retain cursor, undo, file safety, formatting and layout. The roadmap currently places page view before live formatting; decide implementation slices with the owner without diminishing the goal of all three modes.

**Bluetooth (#172):** offer a simple flow to find, pair, connect, disconnect and remove devices, with advanced controls available. Remember whether Bluetooth was on or off across restart. Research automatic reconnection, audio fallback, headset and keyboard support, hardware firmware and recovery; test on actual hardware. Terminal controls remain usable.

**Spotify (#170, #122):** research ways to avoid requiring every user to create a developer key. Compare a shared approved WrOS app and normal sign-in, Spotify Soloist's per-user key and update restrictions, official graphical player/browser, phone-to-laptop audio, and current unofficial-client compatibility. Distinguish account authorization, browsing/control and actual laptop playback. Investigate secure phone-assisted login and its callback; confirm current Spotify terms, approvals and distribution constraints. A graphical-only Spotify experience is acceptable if no reliable terminal option exists. Follow the detailed research prompt in [RC Forward Design Notes](RC-FORWARD-DESIGN-NOTES.md).

**Phone:** primarily a companion for reading and quick Brain notes, with support for future calendar and task management. Manuscript writing on the phone is not a priority. Research offline capture and reading, sync, conflict recovery, accessible small-screen navigation and platform choices; do not assume a phone OS or calendar service. Calendar and tasks are desired future features, not yet assigned an RC.

**General audio:** shelved for now. Ideas include local listening, audio-linked research notes, read-aloud and recording; they are not current priorities. Revisit only when the owner wants to prioritize them.
