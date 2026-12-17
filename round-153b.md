# WrOS, Neon round 153b: one regression from round 153

Round 153 is applied on `neon/sweep-r153`. The coordinator's full check found one app test that
now fails, which your sandbox couldn't run:

```
ui_tests::pdf_capture::pdf_capture_reopen_missing_bytes_same_hash_recovery_and_reattach
panicked at src/ui_tests/pdf_capture.rs:180:5:
assertion failed: desk.shows("stored PDF file is missing")
```

**Why:** before CR249-022, `ensure_media_available` returned `Ok` when the stored copy was gone, and
Outline's *Open source* (`src/app/outline.rs` around line 2070) then showed its own message:
"Unresolved source: the stored PDF file is missing. Your note and quote are intact." Now
`ensure_media_available` returns "The stored attachment is missing" first, Outline passes it up with
`?`, and the writer sees a bare error instead of being told their note is safe.

**Start from the current `origin/neon/sweep-r153`**:
`git fetch origin neon/sweep-r153 && git checkout -B neon/sweep-r153 origin/neon/sweep-r153`.

**Change:**
- Let callers recognise "neither copy exists" without matching on prose: for example a
  `pub const MISSING_ATTACHMENT: &str` in `crates/grimoire-brain/src/bounded_store/filing.rs`
  used for every "The stored attachment is missing" return, or a small helper the app can call.
- In `src/app/outline.rs`, turn that case back into the existing "Unresolved source: the stored PDF
  file is missing. Your note and quote are intact." result, staying in Outline. Other errors from
  `ensure_media_available` (a damaged or replaced copy) keep reaching the writer as they do now.
- Check the two other callers, `src/app/read/pdf.rs:366` (opening a filed PDF) and
  `src/app/overlays/import/inbox.rs:1522` (Open existing copy in Library): when the file is simply
  missing, the writer should get a plain sentence that says the PDF's stored file is missing, not
  "attachment". If their wording changes, update `assets/help/42-read-a-pdf.md` where it describes
  a missing file.
- Keep CR249-022's own test (`rc36_cr249_022`) passing: the function must still fail when neither
  copy exists; only the message the writer sees changes.

**Test:** the failing UI test above is the regression test; it must pass. Don't link the
`grimoire-tui` test binary in the sandbox (disk): run `cargo test -j2 -p grimoire-brain --features
runtime --lib filing` after `df -h /` (at least 1.5 GB free), `cargo fmt --all --check`, and say what
the UI test prints before and after. The coordinator runs the full check.

One commit, subject `Fix CR249-022 follow-up: missing stored PDF shows the unresolved-source
message again`. No saved-format changes, no new dependencies, no credentials. Delete your target dir
before packaging. Deliver `WrOS-Neon-result-r153b.zip` (Python's `zipfile`) with `NEON_REPORT.md` and
`git format-patch origin/neon/sweep-r153..HEAD`.
