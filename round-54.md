# WrOS, Neon round 54: close two EPUB test gaps from the design audit

Round 53 is PR #222 into `rc36/epub`. Thank you; the GIF and WebP double-buffer finding is clearly
written up and safe as it stands. #219 (hostile tests) is merged.

Codex audited the EPUB branch against its design (124 requirements). This round closes two of its
test gaps. Both are tests first; fix a bug only if a test finds one and the fix is small and local.

Branch `neon/epub-gaps` from `rc36/epub` at `d33a50ca`.

## A. Edition correction and filing storage (`crates/grimoire-brain/src/bounded_store/epub.rs`)

Design requirements 3.12-3.13: preview the proposed path before a correction; no-replace rename,
including across author folders; stable identity; one guard scope; bounded durable intent with
fsync, commit and recovery; remove only names it owns that nothing references; no orphan after a
failed import. Existing tests include `reconciles_interrupted_rename_a...`. Add store-level tests for:

1. a correction that changes nothing (no-op), and one that changes only letter case;
2. a move to a different author folder, and the old author folder left alone if it holds other books;
3. two editions sharing one file: correcting one changes only its own credits, and the shared path
   keeps following the first filing edition;
4. an occupied target (a book, an unrelated file, a symlink, a case-folded twin): refused or given a
   collision-safe name per the design, and the occupant untouched;
5. failure injected at each step of the durable intent (after intent write, after rename, before
   commit), then recovery: one readable name, the `files/<sha256>` hard link still the same inode,
   hash unchanged, no orphan;
6. a failed import leaves no staged file, no intent and no catalogue change.

## B. Places, bookmarks and search (`crates/grimoire-core/src/epub/reading.rs`)

Requirements 6.2-6.3 and 8.7:

1. a saved place whose exact text moved: recovered only when the context makes it unique; refused
   when ambiguous; and a last place that can't be resolved falls back to the start of its section
   with the notice text the reader shows;
2. a place inside a figure (anchor on the figure, not text);
3. search query boundary: exactly 128 graphemes accepted and 129 refused, built from multi-code-point
   graphemes (flags, ZWJ emoji, a base with two combining marks), and a hit range that covers whole
   graphemes.

## Off limits

`src/` (Codex is integrating Quote into draft with the new layout), `crates/grimoire-core/src/epub/`
files other than `reading.rs`, `crates/grimoire-core/tests/epub_budget.rs`, `nixos/`, `os/`,
`Cargo.lock`, and limit values.

## Checks

`cargo test -p grimoire-brain epub` and `cargo test -p grimoire-core epub` (report times), clippy
`-D warnings` on both crates, then `gates`.

## Return

`git format-patch d33a50ca`, and `WrOS-Neon-result-r54.zip` with the patches, `NEON_REPORT.md` (each
test and the requirement it covers; anything that failed and what you changed) and the check logs.
Offer it as a download here and paste `NEON_REPORT.md` in the chat.
