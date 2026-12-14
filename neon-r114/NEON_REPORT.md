# Round 114: Brain PR #250 Major findings (bundles, Markdown publish, study capture)

Branch `neon/brain-majors-r114` from `cd49943` (sprint/brain-outliner). Not merged, no PR opened.

| Comment | Verdict | Test (failed on base first?) | Review reply |
|---|---|---|---|
| 4906663315 | fixed | `graph_study_r114::r114_legacy_card_conflict_resolution_keeps_prior_grades` (yes) | When a legacy note has no saved card set, resolving its conflict now seeds identity matching from the legacy card definitions, so the graded card keeps its ID and its reviews. |
| 4906663319 | fixed | `graph_study_r114::r114_grade_refuses_study_state_from_another_revision` (yes) | `StudyState` now records the history tips it was replayed from, and every note edit, conflict resolution and grade refuses with `StudyStateStale` when given a different history. |
| 4906668790 | fixed | `graph_markdown_r114::r114_overwrite_keeps_an_export_visible_throughout` (yes, 2255 gaps seen; linux + runtime) and `r114_interrupted_swap_restores_the_previous_export` (yes) | On Linux the new export replaces the old one with an atomic `renameat2(RENAME_EXCHANGE)`, and an export interrupted between the fallback's two renames is restored on the next export. |
| 4906668802 | fixed | `graph_markdown_r114::r114_export_refuses_a_nonempty_folder_it_does_not_own` (yes) | Exports now write a `.wros-markdown-export` marker, and the exporter refuses to replace a non-empty folder that lacks it. |
| 4906675875 | fixed | `graph_bundle_r114::r114_checkpoint_receipt_covers_pending_updates` (yes) | Checkpoint receipts now hash the parked updates with the snapshot (length-framed, domain-tagged); a checkpoint with nothing parked keeps the plain snapshot hash, so existing receipts stay valid. |
| 4906675883 | fixed | `graph_bundle_r114::r114_import_classifies_unsupported_domain_payload` (yes) | The import classifier checks every subchange against `supported_payload_version` and returns `Unsupported` with no frontier or revision. |
| 4906675893 | fixed | `graph_bundle_r114::r114_store_export_is_consistent_while_a_writer_saves` (yes, 39 of 40 exports invalid in the logged run) | `export_store_dir` now reads the store once and takes both the pinned checkpoint and the record stream from that read. |
| 4906675915 | fixed | `graph_bundle_r114::r114_disk_pin_waits_for_the_publication_lock` (yes) | The read-only store loader holds `publish.lock` in shared mode across CURRENT, the checkpoint slot and the journal tail, so it never reads mid-save or mid-compaction. |
| 4906675918 | fixed | `graph_bundle_r114::r114_restore_blocks_unreplayable_domain_payload` (yes) | Validation reports unreplayable payload versions, the restore plan lists them as blockers, and restore refuses with `UnsupportedPayload` before writing anything. |
| 4906675929 | plan only | `graph_bundle_r114::r114_legacy_only_restore_keeps_explicit_library_id` (yes; `#[ignore]` until the plan lands) | Confirmed: re-exporting a restored legacy-only library loses the ID; the fix needs a persisted library ID, which is a format decision, so this round gives a plan. |
| 4906675940 | fixed | `graph_bundle_r114::r114_inventory_omission_blocks_strict_restore` (yes) | Validation derives the required hashes from the history and treats any the inventory omits as missing, so strict restore refuses them. |

Base failures are in `logs/base-study-r114.log`, `logs/base-markdown-r114.log` and `logs/base-bundle-r114.log`. For the base bundle run, `checkpoint_receipt_sha256` (new) was stood in by the base receipt (snapshot hash) and the new `unsupported_payloads` assertion was left out; every other line is as committed.

## Checks (after the fixes)

- `cargo fmt --all -- --check`: clean (`logs/fmt.log`).
- `cargo clippy -p grimoire-brain --all-targets --locked -- -D warnings`: clean (`logs/clippy.log`); with `--features runtime`: clean (`logs/clippy-runtime.log`).
- `cargo test -p grimoire-brain --locked`: 147 passed, 0 failed, 2 ignored (`logs/test.log`).
- `cargo test -p grimoire-brain --locked --features runtime`: 220 passed, 0 failed, 3 ignored (`logs/test-runtime.log`). The 3 ignored include the plan-only reproduction.
- `python3 -I tools/check-wros.py`: PASS (`logs/check-wros.log`).
- None of the known sandbox-only failures in the brief appeared in these grimoire-brain runs.

## Files touched

- `crates/grimoire-brain/src/graph/study.rs` (new `StudyError::StudyStateStale`), `study/replay.rs`, `study/capture.rs`
- `crates/grimoire-brain/src/graph/markdown.rs` (re-exports `EXPORT_MARKER`), `markdown/publish.rs`
- `crates/grimoire-brain/src/graph/bundle.rs` (re-exports `checkpoint_receipt_sha256`), `bundle/authority.rs`, `bundle/export.rs`, `bundle/format.rs`, `bundle/restore.rs`
- New tests: `tests/graph_study_r114.rs`, `tests/graph_markdown_r114.rs`, `tests/graph_bundle_r114.rs`

No file owned by r108, r112 or r113 was changed. No `Cargo.lock`, CI, `os/scripts`, `flake.lock`, v1 format or envelope change.

## Integrator notes

- **Public API additions:** `StudyError::StudyStateStale`; `StudyState::tips()`; `markdown::EXPORT_MARKER`; `bundle::checkpoint_receipt_sha256` and `PinnedGeneration::receipt_sha256()`; `InspectionReport::unsupported_payloads: Vec<(Domain, u32)>` (a new public field, so any struct literal outside the crate breaks; none exist in this repository).
- **Study callers** must pass the same history the `StudyState` was replayed from. Callers that replay, then append, then grade with the old state now get `StudyStateStale`; replay again after each append.
- **Markdown export:** the first export into an existing non-empty folder with no marker is now refused with `InvalidDestination`. Earlier exports made before this change carry no marker, so overwriting one of them once needs an empty or new folder. Integrator choice: accept that, or treat a folder whose files all look like an earlier export (only `.md` files plus the index) as owned.
- **Markdown swap:** atomic exchange is used only on Linux with the `runtime` feature (libc is already an optional dependency there). Other platforms keep the two-rename fallback, now with recovery of an interrupted swap.
- **Checkpoint receipts:** senders must use `checkpoint_receipt_sha256` (or `PinnedGeneration::receipt_sha256()`), not `checkpoint_sha256`, when the checkpoint has parked updates. `checkpoint_sha256` still names the snapshot file digest in the bundle manifest; that format is unchanged.
- **Reader locking:** `pin_store_dir`, `export_store_dir` and anything using the read-only loader now wait while a writer holds `publish.lock`. Readers never create the lock file and never take `writer.lock`.
- **Omitted attachments:** `validate_bundle` now lists inventory-omitted required hashes in `missing_blobs`. Lenient restore still succeeds and reports them.

## Plan for 4906675929 (legacy-only library ID)

Reproduction: `r114_legacy_only_restore_keeps_explicit_library_id` (ignored). Export a legacy-only library with `explicit_library_id`, restore it, re-export with default options: the manifest's library ID is `None`.

Root cause: a legacy-only history has no graph command, so `History::library` is `None` after reopen, and nothing else in the restored library records the ID. The first graph command later mints a new ID (`placements.rs` `library()` falls back to `LibraryId::generate`).

Options, in the order I suggest:

1. **Persist it beside the store** (smallest): restore writes `<library>/library-id` when the manifest has an ID and the history has none; `export_library_dir` reads it as the default `explicit_library_id`; the writer path that mints the first graph command reads it before generating. Touches the library layout (a new persisted file) and `graph/items/placements.rs` (r112), so it needs sign-off.
2. **Publish the ID into the journal at restore**: restore appends one graph command that carries the ID. Needs a command type with a no-op change, because `Command::validate` rejects empty `changes`; that is an envelope or domain decision.
3. **Refuse** restoring a legacy-only bundle with an explicit ID until 1 or 2 lands. Safe but blocks a valid use.

Proposed patch for option 1, outside this round's files (`graph/items/placements.rs`, owner r112): replace `history.library.unwrap_or_else(LibraryId::generate)` with a lookup that first reads the persisted `library-id` file passed in by the caller, so the first graph command reuses the restored ID.
