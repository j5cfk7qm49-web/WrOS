# Old Brain stores

Brain data saved by earlier store libraries, so a version move can prove it still opens.
`tests/old_stores.rs` opens a copy of it, checks every part, adds to it, closes it and opens
it again. Every word in it is invented.

## How it was made

- **Code:** WrOS `development` at `193fce39` (25 December 2026).
- **Versions:** `loro` 1.20.0, `rusqlite` 0.43.0 (bundled SQLite), `fsrs` 7.0.0, as
  `crates/grimoire-brain/Cargo.toml` had them in that commit. Rust 1.100.1, Ubuntu 24.04, x86_64.
- **Command:**

  ```sh
  WROS_WRITE_OLD_STORES=1 cargo test -p grimoire-brain --features runtime --locked \
      --test old_stores -- --ignored write_old_store_fixtures
  ```

  `write_library` in the test file is the whole recipe. Without `WROS_WRITE_OLD_STORES=1` the
  ignored test does nothing, so `--ignored` runs never replace the fixture. Only make it again
  on purpose, with the versions you want to keep proving, and say so in this file.

## What is here

| Path | What it is |
|---|---|
| `library/` | A library as `PagedBrain::open_library` leaves it: `device-id` (fixed at 4242 so stored IDs don't change) and `store/` (the checkpoint manifest `CURRENT`, one checkpoint snapshot, the journal of saves and the two lock files). |
| `cache/live.sqlite` | The SQLite read model that version kept in the machine's cache for this library. The app rebuilds it from the journal, but a new `rusqlite` must open it or rebuild it. |
| `expected.json` | The stored IDs of everything below, and when each card is next due, to the second. |
| `SHA256SUMS` | The checksum of every file above. Each test checks it first, so a changed byte fails. |

Left out: `library/readable/`, the plain-text copies of notes, which are written again on
every open.

The library holds today's page, three pages, a note placed in two outlines (and edited
since), a claim and a source joined by a link and by a named relationship with details, a
tag on two notes, a type with an essential date field filled in, a book with a PDF highlight
and an EPUB highlight, two cards with three reviews each (one a lapse), an item deleted
everywhere, a checkpoint, and a save made after the checkpoint.

## Cut-off saves

The two cut-off cases are made from a copy at test time, so the fixture stays small: half of
the newest save written to its temporary `.new` file, and the newest save cut to half its
length under its own name. The bytes are still the earlier version's.
