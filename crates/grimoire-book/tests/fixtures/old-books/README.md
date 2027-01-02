# Old book files

A project saved by the pinned `loro`, so a version move can prove that it still opens.
`tests/old_books.rs` opens a copy of it, checks all of it, merges it, writes in it, closes it
and opens it again. Every word in it is invented.

## How it was made

- **Code:** WrOS `claude/rc37-fix-open` at `46bca128` (26 December 2026).
- **Versions:** `loro` 1.20.0, as pinned in `crates/grimoire-book/Cargo.toml`. Rust 1.100.1,
  Ubuntu 24.04, x86_64.
- **Command:**

  ```sh
  WROS_WRITE_OLD_BOOKS=1 cargo test -p grimoire-book --locked --test old_books -- \
      --ignored write_old_book_fixtures
  ```

  `first_days` and `more_days` in the test file are the whole recipe. Without
  `WROS_WRITE_OLD_BOOKS` the ignored test does nothing, so an `--ignored` run never replaces
  the fixtures. Only make them again on purpose, with the version you want to keep proving,
  and say so in this file.

## What is here

| Path | What it is |
|---|---|
| `laptop/` | A project's folder as WrOS leaves it. Git leaves `.grimoire/` out, so it's called `grimoire/` here. The book file, the one before it and three saves after it are in `grimoire/book/`; the empty `lock` is left out. |
| `drive/other-fits.wros` | The second laptop's file, with changes that merge without a question. |
| `drive/other-asks.wros` | The same laptop a little later. Both have changed one paragraph, so the writer is asked. |
| `drive/shortened.wros` | The first laptop's file with a shortened history. |
| `drive/forgotten.wros` | The first laptop's file after *Forget*. |
| `expected.json` | What the code that made it read in each file, and what each merge came to. |
| `SHA256SUMS` | The checksum of every file above. Each test checks it first, so a changed byte fails. |

The project has chapters in two parts, scenes with title, status, emphasis, a comment, a
scene break, a list, Windows line ends, an emoji and Chinese, a character and its settings.
In its past are a new scene, a deleted scene, a deleted note, a paragraph carried to another
chapter, a chapter that got another name, one merge that needed no question and one that was
answered with *both*.

## Saves that were cut off

They are made from a copy when the test runs: the newest save is cut at four places. The
bytes are still the pinned version's.

## Going back

These files only show the way forward. The top of `tests/old_books.rs` says how to try
whether the version before opens what this one writes.
