# WrOS (Writer’s OS) architecture

> History. This was the architecture page until RC37. It describes the work by milestone,
> from the Debian prototype on. [ARCHITECTURE](../ARCHITECTURE.md) describes the system today.

## Scope and non-negotiable boundaries

WrOS — Writer's OS runs on NixOS 26.05. Grimoire is the unified writing and
Settings shell. greetd and PAM authenticate the writer before the session starts.
[UNIFIED_SHELL](../UNIFIED_SHELL.md) records the earlier design work.
The editor is extended in place. Ordinary writing must remain offline, unprivileged and usable without AI, a GPU, cloud authentication or a desktop. The project is independent and has no implied NaNoWriMo affiliation.

Preserve upstream Markdown/YAML, atomic saves, conflict checks, history, resume and recovery. Add versioned state alongside them; never migrate manuscript text merely to implement a UI widget. [AUDIT](AUDIT.md) is the baseline.

## Layers

```text
UEFI / GRUB -> NixOS kernel + systemd initrd -> LUKS unlock -> systemd
  -> systemd-vconsole-setup -> wros-keyboard -> greetd / wros-greeter / PAM
  -> non-root wros-session -> grimoire (under sway by default, or on the text console)
       |
       + Ratatui + App (existing editor/autosave/history/conflicts)
       + Deck (home, dual-editor workspaces, tutorial, cached settings)
       + Pins (metadata-only references, cached Project readers, explicit source editing)
       + Journal (append-only observation API, separate original reflection sources)
       |   + bounded request queue -> system worker -> wros-sys::Backend
       |       + Linux: fixed nmcli/brightnessctl/systemctl/pkexec arguments
       |       + Simulated: explicit label, no hardware/network writes
       + grimoire-core (ordinary files and new portable domain services)
       + grimoire-book (a project's one book file: its history, its plain Typst copies, and
       |   which side wins when both changed; it knows nothing of the screen)
       + grimoire-app (existing portable mobile/front-end service API)

privileged keyboard helper: fixed layouts only, root-owned files only
  -> independent 15-second systemd timer -> restore committed layout
```

`crates/wros-sys` knows OS capabilities but not manuscript contents. It never receives a project path or text. `grimoire-core` and `grimoire-app` remain free of Linux privilege/service dependencies. The TUI uses both layers. Pinned external Python analyzers already run in bounded optional workers.
Google Drive backup and readable sync use separate background workers.
`crates/wros-shell` now provides reusable bounded navigation/preferences,
notifications and Ratatui menu presentation without editor, authentication,
filesystem, process or privilege dependencies. `src/app/shell.rs` adapts native
categorized Settings to retained editor objects and the existing service worker.
The shared library also owns the original Grimoire palette/theme-file code and
panel geometry used by native login/layout and installer presentation. Current
greeter, timezone, lock and display work builds on the Debian-era results in
[archived STATUS](STATUS.md). NixOS declares these services in
`nixos/modules/`. Wi-Fi enrollment and encrypted offline installation are
implemented; current NixOS checks are defined in `flake.nix` and `nixos/tests/`.

## Implemented vertical slice

- Debian VM prototype (rc13 and earlier): Debian 13 (trixie) rootfs recipe and regular-file UEFI GPT disk assembler; no custom kernel, desktop, block-device formatter or host mount operation.
- Debian VM prototype (rc13 and earlier): tty1 session wrapper refuses root; PAM remains the authentication boundary. VM-only autologin is conspicuously marked and networkless acceptance tests use a disposable COW layer.
- Current NixOS images come from `flake.nix`; the live installer partitions and encrypts the selected disk.
- Fixed system request types and backend trait; bounded background command queue, bounded captured command output, subprocess deadline, explicit unsupported/error state.
- Root-owned console keymap application before tty1 login and an independent systemd preview/revert transaction.
- Home widgets derived from existing project/session data, hide/reorder configuration, dual-editor workspace slots, cursor/selection/free scroll, outline width and secondary proportion, additive safe shortcut aliases.
- Strict focus hides retained references and removes them from focus traversal.
- The catalog contains 50 tutorial lessons, each with a real completion event. Opening a tool alone does not prove its task was completed.

This slice is not the full requested OS. See [FEATURE_MATRIX](../FEATURE_MATRIX.md).

## Persistence and concurrency

| State | Location | Ownership / behavior |
|---|---|---|
| Manuscript and notes | Existing Markdown + `project.toml` | Existing core is the source of truth; YAML frontmatter remains raw |
| Autosave/history/recovery | Existing `.grimoire/` facilities | Unchanged save guards and recoverable copies |
| Selected workspace, both document/selection/cursor/scroll states, pane sizes, card-ID sets, 22 widgets, launch/low-power preferences | `.grimoire/writingdeck/layout.json` | Schema v3; v1/v2 migrate in memory; bounded guarded save; unknown/unreadable/future schema preserved |
| Scratch references, promotion receipts, handoff provenance/settings | `.grimoire/writingdeck/workflow.json` | Schema v1; no prose; bounded clone/validate/guarded-save; Prepared before exclusive scene creation |
| Scratch and handoff originals | `notes/scratchpad/NNNNNN.md`, `notes/handoff.md` | Ordinary Markdown/YAML; explicit owner-aware Project editing; no preview writer |
| Pin references/presentation | `.grimoire/writingdeck/pins.json` | Schema v1; no copied bodies, bounded quote anchors; guarded clone/validate/save transactions; containment/alias checks on input/tick, no render I/O |
| Journal facts / reflections | `.grimoire/writingdeck/journal/YYYY-MM-DD.json` / `notes/journal/YYYY-MM-DD.md` | Bounded schema-v1 guarded per-date append; sampled saved Project counts, explicit unavailable metrics; manual original source through existing owners; no draw I/O |
| Operation counts, origins, source references and observed clock spans | `.grimoire/writingdeck/ledger/YYYY-MM-DD/{session}-{part}.json` | Schema v1; 128-group/1 MiB parts; guarded prefix publication/retry; no manuscript body or crash-tail completeness |
| Advanced settings/goals/calendar/sprint/results/optional awards | `.grimoire/writingdeck/productivity.json` | Schema v1; bounded validated original-preserving metadata; timer anchors deliberately not serialized |
| Frozen daily assignments/acceptance/completion/rerolls | `.grimoire/writingdeck/challenges/YYYY-MM-DD.json` | Schema v1; civil date + zone/offset/profile/source stamps; explicit measured/self-report evidence |
| Spark corpus | Compiled original `spark-corpus.json`, immutable identified TSV sources/decision manifest | Original AI-assisted wording; version/text/file hashes, license/attribution; no human/legal attestation |
| Spark reference history/settings/exports | `.grimoire/writingdeck/spark/state.json` | Schema 1; guarded 64 MiB; history 128/favorites 64/dismissals 128/recent 12 (receipts bounded by 64 MiB file limit); no prompt or manuscript body |
| Fixed Spark daily / optional assignment | `spark/daily/YYYY-MM-DD.json` / `spark/assignments/YYYY-MM-DD.json` beneath WrOS metadata | Original IANA date/zone/version frozen; optional explicit assign/accept/self-report, not measured M5 IDs |
| Spark original outputs | `notes/sparks/*.md`, workflow scratch source, `manuscript/98-Spark-*-experiment.md` | Prepared → exclusive create → ready; edited originals retained; independent scene initially empty and compile-excluded; no cross-file power-cut transaction |
| Tutorial progress | `.grimoire/writingdeck/tutorial.json` | Schema v1; verified event, skip and replay state; guarded save |
| Shortcut aliases | `paths::data_dir()/writingdeck/shortcuts.json` | Per-machine v1; conflicts/unreadable files are not overwritten |
| Committed console layout | `/etc/writingdeck/keyboard.json` | Root-owned; application changes only through helper/polkit |
| Preview token + monotonic deadline | `/run/wros/keyboard-preview.json` | Root-only, boot-ephemeral; never a manuscript setting |
| System identity | `/etc/wros/version`, `/etc/wros/release`, `/run/current-system`, `flake.lock` | WrOS version, NixOS base, active system closure and pinned build inputs |

`sync::save_guarded` detects ordinary external state changes. It is not a lock against an unrelated writer racing between check and rename. The M3b registry enforces exclusive ownership of the open views by project-contained canonical path and Unix device/inode, retaining missing-file leases and refreshing identity after atomic replacement. It is not an OS lock or cross-process compare-and-swap. Unknown schema versions must be rejected rather than normalized into older state.

Workspace restoration deliberately gives the existing newer resume record precedence on startup. Explicitly choosing a workspace restores both positions/selections/free scroll, active role, visibility and ratio. Invalid UI preferences must never prevent manuscript autosave.

## Document engine and next domain services

Commonplace stores stable note and field IDs in a paged Loro operation journal. A
checked update reaches disk before the editor acknowledges a save. The store
keeps the writer lock and can retain two checked checkpoint generations. A
separate short publication lock lets encrypted backup pin immutable files.

The disposable SQLite database holds the outline, tag and backlink indexes,
field values and FTS5 search. Its version covers both the schema and the Loro
frontier. Ordinary edits and moves update indexed rows in one transaction.
The Markdown worker writes one affected root page at a time and publishes a
version after the queue is complete. The next open can rebuild missing copies
and the index from the journal.

Write keeps an `outline_tag` in `project.toml`. Outline beside Write uses that
tag as its filter and applies it when creating a note from that pane.

1. **Document/pane registry — Tested M3b:** `crates/grimoire-core/src/documents.rs` owns file identity; `src/app/documents.rs` moves/swaps complete Editor contexts (never cloned on each frame). `App.editor/open` is the active context; the other keeps geometry, caret/manual-scroll and click state. Pure render/position/save-resume operations borrow a role via a temporary context swap; input activation additionally flushes both and changes focus. Both contexts flush to their original Project nodes, including inactive bulk edits and recovered words. The registry is validated before saves, external adoption and editor replacement; unsafe alias changes keep both buffers and attempt recovery. A duplicate-file selection focuses its current owner. Core source fingerprints remain the existing save guard, not a new unsafe write path. See [WORKSPACES](../WORKSPACES.md) for threshold/layout/rename behavior and boundaries.
2. **Pins — Tested M4a:** portable `pins.rs` metadata store, case-sensitive semantic heading/quote resolution and bounded retained preview rows; TUI cache maps canonical identities to authoritative Project nodes. Card/sidebar/dashboard reads never create writers. Explicit source editing reuses document ownership/save/recovery, including refusal to guess between two externally aliased retained editors. Card lifecycle is metadata-only recoverable archive/Trash, never source deletion. See [PINS](../PINS.md). **Journal — Tested initial M4b**: portable daily append API records actual sampled saved Project counts, offsets/request boundaries and unknown metrics; reflections are separate ordinary Notes Markdown. Cache/input adapter reuses exclusive editor ownership/save/recovery and read-only modal/paste guards. See [JOURNAL](../JOURNAL.md). **Scratchpad/handoff — Tested M4c:** `workflow.rs` stores references/Prepared→Ready receipts, never prose; exclusive independent scene creation preserves the original. Handoff is user-authored ordinary Notes shown on next app/project open after recovery priority, not an inferred intention or reboot/time fact. Source editing reuses the same registry/save/recovery path. Workspaces add explicit empty original starters and global-card ID sets, not copied bodies. See [WORKFLOW](../WORKFLOW.md) and [WORKSPACES](../WORKSPACES.md). The sampled journal remains separate from M5 recorded operations and does not infer unobserved gross/time.
3. **Productivity — Tested initial M5:** `measure.rs` / opt-in Editor range receipts preserve word identity/classification; `accounting.rs` records bounded metadata-only parts and conservative observed inter-edit spans using injected clocks; `productivity.rs` and `challenges.rs` provide goals/calendars/sprints/optional awards/frozen civil-date tasks. `src/app/productivity.rs` owns captured original-editor operations, save/checkpoint barriers and cached reader/widget rows. Unassigned time/word gaps stay unavailable. Native source counts remain separate; no exclusive typing, all-day crash coverage or indefinite archival claim. See [DAILY_CHALLENGES](../DAILY_CHALLENGES.md).
4. **Implemented M6 Story Spark:** immutable identified original source drafts compile to 1,047 accepted plots and 84 exercises with complete text/source hashes, attribution and explicit agent-review limits. The cached reader uses persisted reference-only selection/history/favorites/filter/receipt state, fixed IANA civil-date daily results and actual M4/M5 source-safe actions. Combined selection uses drafting exercises and explicit compatibility; no Cartesian plot-count inflation or runtime model/network generator. See [STORY_SPARK](../STORY_SPARK.md).
5. **Implemented M7a diagnostics:** immutable EditorBody/MarkdownFile snapshots, checked byte/scalar/UTF-16 projections, one lazy bounded thread/two documents and actual-source stale rejection. Optional exactly pinned Harper/Brill/POS 2.13 includes neural inference and requires explicit permission; native spelling stays independent. Native cancellation rejects publication but is nonpreemptive. Only current literal alternatives use the existing editor/undo/Replace accounting path. Dialogue remains prose. [Source/permission/evidence limits](../WRITING_CHECKS.md). M7b source adds pinned Nabokov/proselint adapters, cross-engine precedence, WordNet/voice and a ranked dashboard; fresh qualification is recorded separately in [M7B](../M7B.md). The image now stages only an exactly verified Python payload and retains its package notices.
6. **Continuity/revision:** explicit facts with scene references, quote/context text anchors, named immutable checkpoints and reversible variants. Inferred issues remain suggestions, not definite contradictions.
7. **Publishing/backup:** one export validation model; real footnote parts/pagination tests; opt-in versioned, cryptographically verified off-device backups; a separate conflict-aware sync protocol. Never confuse local Git history, rclone copy and Google Docs round trips.

## Security and services

Use NetworkManager/logind/UPower/brightnessctl and services declared in the NixOS modules; do not create a root application server accepting arbitrary commands. The first helper accepts only four registered layout IDs and token-bound preview/confirm/cancel. The writer policy grants only that exact executable to active local members of both `wros` and the `writingdeck` compatibility group; there is no passwordless general sudo rule.

Power requests are user-confirmed and require successful manuscript saves. Normal development does not install appliance login/polkit policies. Timezone, sound, signed generation updates, installer account creation and screen-lock integration are implemented. Physical qualification remains separate. An upstream authenticated tty2 is the maintenance path; a passwordless VM demo cannot provide production authentication or recovery guarantees.

The [manual warm-screen service](../WARM_SCREEN.md) adds a separate fixed polkit
endpoint, root-owned transaction state and a non-setuid bounded libdrm bridge.
The same worker handles its typed status/preview/Keep/Cancel requests. It scales
captured calibration, verifies all outputs/readback and arms independent systemd
rollback before writing colors. Unsupported or externally changed displays are
refused. The editor never owns credentials, privileged device handles or timers.

Encrypted NixOS installation, authenticated login, guarded lock/suspend and signed generation updates with rollback are implemented. Physical acceptance and firmware/Secure Boot qualification remain separate. The retained passwordless Debian VM-demo image is historical test machinery and must not be deployed to a laptop.

## Performance design

No system command runs from drawing or key handling. OS status is on demand and cached; the backend has no manuscript data. Low-power UI mode reduces redraws to one second and disables the spectrum; input events still wake immediately. Python/spaCy whole-project jobs must be opt-in/debounced and benchmarked before shipping. Their budgets are not inferred from the current Grimoire VM RSS.

Pin scroll/presentation currently commits synchronous guarded metadata transactions. Large-card/document CPU, metadata latency and flash-write budgets remain acceptance work; rendering is file/command-free but is not claimed constant-time in source length.

## Verification

Unit tests exercise persistence, invalid versions, conflicts, safe alias validation and monotonic preview state. Rootless Python tests inject the helper's runner/clock. Real QEMU UEFI tests check the actual tty1 screen, non-root process, polkit eligibility, real console mapping and systemd-timed revert. [TESTING](../TESTING.md) separates those from all remaining hardware/credential tests.


## NixOS operating-system layer and paths seam (`0.1.0~rc14`)

System binary and helper paths in `src/` and `crates/wros-*` are centralized in `crates/wros-sys/src/paths.rs`, `crates/wros-shell/src/paths.rs`, and `crates/wros-input/src/paths.rs`, keeping Debian defaults when compiled with stock Cargo and accepting `option_env!("WROS_PATH_*")` overrides from [`nixos/pkgs/paths.nix`](../../nixos/pkgs/paths.nix) when built under Nix. See [`NIXOS_BASE.md`](../NIXOS_BASE.md).
