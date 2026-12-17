# WrOS, Neon round 146, part a: music player and repeat imports

Rounds 141 and 142 are merged into `development` (pull request 258). Astra (a separate reviewer)
read Neon's round 141 files line by line and found the Majors below. They go on a new branch,
`neon/sweep-r146`, cut from `development`. **Start from the current `origin/neon/sweep-r146`**:
`git fetch origin neon/sweep-r146 && git checkout -B neon/sweep-r146 origin/neon/sweep-r146`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix (each finding names
  the test it wants). Subject: `Fix <finding id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every existing test working.
- If a fix changes what a writer sees or is told, update the help topic for it in the same commit
  (casual, plain, short sentences, no em dashes, menu paths with `›`).

**About building: don't link test binaries this round.** The sandbox disk is shared with another
Neon session that is running its tests, and both can't fit. Instead:
- `cargo clippy -j2 --workspace --all-targets -- -D warnings` (this type-checks every test too),
  with `CARGO_TARGET_DIR=/tmp/target-r146`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`
  and `CARGO_PROFILE_TEST_DEBUG=0`;
- `cargo fmt --all --check`;
- delete `/tmp/target-r146` before you package.
The coordinator runs every test you add before and after your fix on a bigger machine, so make
each test fail on the old code for the reason the finding gives. Say in the report, for each test,
what it should print when it fails on the old code.

**NRISK-141-001 note:** the fix must not change what is saved on disk (the library file format).
Find the existing edition by an exact identity check that isn't capped at the first 32 results.

Your files: `src/library.rs` (the Jukebox only), `src/music/*.rs`, `src/app/read.rs` (only
`accept_import` and `keep_in_commonplace` and their helpers),
`crates/grimoire-brain/src/library_projection.rs`, their tests, and the help topics for music and
the library. Nothing else. **Do not touch `apps/mobile`.**

Deliver `WrOS-Neon-result-r146a.zip` with `NEON_REPORT.md` (a table: finding id, verdict, fix
in a line, test, expected failure on the old code, checks run) and
`git format-patch origin/neon/sweep-r146..HEAD`. No credentials, and never ask for any.

## Astra's findings

### NRISK-141-001 · Major · real

src/app/read.rs:630,888 accept_import and keep_in_commonplace use the first 32 substring results for identity. Once 32 titles such as A Study 01 through A Study 32 precede Study, an existing Study edition is outside every check (library_projection.rs:98–101). Each repeat bibliography import or identical catalogue pick creates another work. Notes and attachments remain on the earlier work. Raising the limit only postpones this.

Check identity across all candidates with bounded pages or a dedicated lookup. Reuse the edition key before creating a work.

Seed those 32 titles and Study. Pick the identical Study twice and reimport it. Require the original key and unchanged work count.

### NREV-141-012 · Major · real

src/library.rs Jukebox::step and play_at move idx before load succeeds. Play A then skip to unavailable B. A continues on a request error while src/music/local.rs Local::state reports B with A's progress. A successful request truncates the same backing file while A's decoder is still reading it. After A ends, advance_if_finished ignores errors and retries on every poll, bypassing Local's queue backoff.

Keep the navigation cursor separate from the playing track. Stage each download in its own temporary file and switch playback only after decode succeeds. Back off after failed automatic advancement.

Use a fake loader and sink. Fail B before download and during decode. Check A's bytes, title and progress stay paired, manual Next can reach C, and an empty sink with all downloads failing does not cause repeated requests on consecutive polls.

### NREV-141-013 · Major · real

src/library.rs Jukebox::load streams the whole Jellyfin or Plex response to a temporary file with std::io::copy. There is no byte limit or free-space reserve. With 1 GiB free, a 1.5 GiB lossless concert at 8 MiB/s fills the temporary volume in about 128 seconds, inside the five-minute timeout. A failed copy leaves the partial file until replacement or drop.

Set a download budget that reserves free space, enforce it while copying even without Content-Length, and discard the partial file on error.

Use a local generated reader and a small injected capacity. Check a response one byte over budget fails with the reserve intact and no partial file.

