# WrOS, Neon round 148, part a: raise the capacity limits

Astra (a separate reviewer) found that five stores stop working after months of ordinary use: pins
and scratchpad notes stop at 256 (trashed ones still count), Spark stops after 128 experiments,
sprint history stops at 128 runs, and milestone restores fill `variants.json` past 1 MiB. The limits
exist so a damaged or runaway file is refused instead of freezing WrOS. **The owner's decision:**
give each of these five stores its own 64 MiB size limit and drop the count limits, so ordinary use
never reaches them. The 64 MiB size check keeps the protection.

What to do:
- Give each store its own byte limit of 64 MiB (`64 * 1024 * 1024`). **Leave the shared
  `statefile::MAX_BYTES` (1 MiB) alone** for every other file: add a way to read a store with its own
  limit (for example `Store::load_with_limit`) and use it only for these five.
- Remove the count limits on these stores (pins 256, scratchpad 256, Spark receipts 256, sprint
  history 128, calendar 121, and the Settings validation of those bounds). Where a count limit
  guards something else (a loop, a list shown on screen), keep that guard but make sure it doesn't
  stop saving.
- Spark: check that both parts of an export (Save and Scene) can be written before starting.
- Tests: fill a store past the old limit and show the next save works; show a file over 64 MiB is
  still refused.

Your files: `crates/grimoire-core/src/{statefile,pins,workflow,spark,milestones,settings}.rs`,
`src/app/{pins,workflow,spark,milestones}.rs`, `src/app/productivity/{settings,input}.rs`, their
tests, `CHANGELOG.md`, and the help and docs that state these limits. **Not** the productivity
ledger (`accounting.rs`): another session does that.

**Start from the current `origin/neon/sweep-r148`**:
`git fetch origin neon/sweep-r148 && git checkout -B neon/sweep-r148 origin/neon/sweep-r148`.
Another Neon session works on the same branch at the same time, on other files, so stay inside
your file list.

Rules:
- One commit per finding, with a test that fails without the fix. Subject: `Fix <id>: <what changed>`.
- **No saved-format change.** Files must keep their current layout and fields, so an older WrOS
  can still read anything that stays under its old limits. Only the limits change.
- Keep every existing test working, and update the tests that pin the old numbers.
- Add one line per change to `CHANGELOG.md` under the unreleased rc36 section, saying plainly that
  WrOS rc35 cannot open the file once it grows past rc35's old limit.
- Update any help or doc that states the old limit (`grep -rn` for the old number in `assets/help`
  and `docs`). Style: casual, plain, short sentences, no em dashes.
- **Do not touch `apps/mobile`.**

**Building:** don't link the `grimoire-tui` test binary (shared disk). `grimoire-core` is small,
so do run its tests: `cargo test -j2 -p grimoire-core` and show each new core test failing first.
Type-check the rest with `cargo clippy -j2 --workspace --all-targets -- -D warnings`, then
`cargo fmt --all --check` and `python3 -I tools/check-wros.py`. Use `CARGO_TARGET_DIR=/tmp/target-r148a`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, and delete the
target dir before you package. For tests in the app binary, say what each should print when it
fails on the old code; the coordinator runs them on a bigger machine.

Deliver `WrOS-Neon-result-r148a.zip` with `NEON_REPORT.md` (a table: finding id, what changed,
test, failure before the fix (as run, or expected), checks run) and
`git format-patch origin/neon/sweep-r148..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NRISK-142-001 · Major · owner

src/app/milestones.rs restore_reviewed_body requires saving the current scene into variants.json for every restore, even a single passage from a milestone. After 51 variants of 20,000 plain ASCII bytes with short names, a 40,000-byte recovery copy alone puts the file above statefile::MAX_BYTES (1 MiB). There is no UI path to remove a variant. The documented snapshot cap thus also blocks recovery of existing versions, including from the separate milestone store. Old data is preserved.

Owner decision before a writer accumulates about 50 such versions across a project, roughly a year at one a week. Offer explicit archive and removal with confirmation and show the space needed for recovery. Keep the recovery requirement and existing schema.

Fill the variant store as above, restore one changed passage from a milestone and check the original stays intact on refusal. After freeing capacity through the UI, verify the restore works and the full pre-restore copy remains accessible.

### NRISK-143-001 · Major · owner

src/app/productivity/settings.rs:157 new_advanced_sprint_with_spark refuses to archive the previous result at 128 history entries. After 129 stopped or completed sprints, number 130 fails permanently for this project (about 65 writing days at two per day). The suggested archive action does not exist. input.rs:247 similarly prevents replacing calendar 121. Core Settings validates both bounds.

Decide an explicit export and archive policy before roughly two months of twice-daily use. Preserve old results and compatibility. Avoid silent eviction.

Seed 128 history entries plus a finished sprint. Attempt another, archive with consent, reopen and start successfully. Cover 120 prior calendars too.

### NRISK-143-003 · Major · owner

src/app/spark.rs:364 capture_spark exports Save and Scene separately. Engine::export (core spark.rs:964) never releases its 256 receipts. The 129th distinct experiment fails, about four months at one a day. With 255 receipts the last slot can be consumed by Save before Scene fails. Even new ordinary Spark saves then fail.

Choose a durable receipt archive before 128 daily experiments. Retain retry identity and prepared records. Check capacity for both parts before starting.

Seed 255 ready receipts, request a new experiment and verify no stranded partial result. Verify new exports after archival and retry an archived result without duplicating it.

### NRISK-143-004 · Major · owner

src/app/workflow.rs new_scratchpad and on_workflow_key only change life on Delete. Core workflow.rs:331,390 counts every reference including Trash. The 257th note cannot be created even with empty Active and Archive, after roughly 8 months at one a day. Spark can write a scratch file before adopt_created_note rejects it.

Choose an explicit metadata retirement path before 256 notes. Preserve original Markdown, promotion records and stable IDs. Preflight scratch capacity in Spark.

Trash 256 scratch references, try a new one and a Spark scratch capture, then verify recovery after archival with originals unchanged.

### NRISK-142-002 · Major · owner

src/app/pins.rs try_pin_document calls State::add (core pins.rs:214). Archive and Trash only change life at line 243. After 256 cards, even trashing all of them leaves new pins blocked. At one per day this takes about eight months. Relinking a restored card retains old anchor and scope.

Choose explicit retirement or reuse of trashed pin metadata before that point. Preserve source files and avoid reusing IDs referenced by workspaces.

Create and trash 256 pins, exercise retirement and pin a different source. Check old workspace references cannot select the new card.

