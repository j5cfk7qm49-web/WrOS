# WrOS, Neon round 47: review fixes for Quote into draft (PR #218)

Your round 45 patch is PR #218 (`neon/epub-quote` into `rc36/epub`). I merged `rc36/epub` into
it (it now has development, including #216, so `neon-check.sh . rust` should fit again). Tip:
`8df289ac`. Start from there.

CI found one failing test and the reviewers (CodeRabbit, Greptile) left 13 comments. I checked
them against the code; below is what to fix. As always, check each claim yourself first. If a
claim is wrong, don't change the code: say why in the report.

## 1. The failing test (both Rust suites)

`ui_tests::bar_ui_tests::nothing_in_ctrl_k_is_missing_from_the_bar` fails: *Quote into draft…*
is in Find anything (`Ctrl-K`) even when no EPUB is open, but the bar only shows it while an EPUB
is open in read. Offer the `Ctrl-K` entry under the same condition as the bar row (read view,
EPUB open), dimmed or explained the same way. Don't add it to the test's exemption list.

## 2. Block quotes swallow the writer's prose (Major, both reviewers)

`format_quote_markdown` puts a paragraph break before a block quote but none after the marker. At
`Lead |tail` the editor appends `tail` to the last `>` line, so the writer's own words become
part of the quotation in exports. When text follows the cursor, end the block quote with a
paragraph break, inside the same Undo step. Add nothing when nothing follows. Tests: block quote
into the middle of a paragraph, at the end of a paragraph, and at the end of the document; export
each through MLA and check `tail` is outside the quotation.

## 3. Grapheme boundaries (both reviewers)

`next_grapheme_end` uses its own short list of combining marks and works per styled run. A
selection ending on a flag (🇺🇸), a Hebrew vowel point, or a combining mark that starts a new
styled run loses part of the character. Use `unicode_segmentation` (already a dependency; the
reader uses it in `crates/grimoire-core/src/epub/layout.rs` and `reading.rs`) over the combined
text of the runs, then map the selected byte range back to the runs and their styles. Tests for
each of those three cases.

## 4. Image fallback text offsets (both reviewers)

On the console, `emit_figure` (`layout.rs` ~745) shows `[Image: {alt}]` and maps offsets from
byte zero of that string. Extraction maps bare `alt` (or the caption) from byte zero instead, so
selecting `Li` in `[Image: Lighthouse]` quotes the wrong letters, and a caption can be quoted
that wasn't selected. Make extraction use the same text and offsets the reader displayed, then
decide what to quote: I'd quote the selected part of the alt text without the `[Image: ` label,
and the caption only if it was selected. Test both.

## 5. A cursor where the citation can't work (CodeRabbit)

Inside a fenced code block (and inline code, if the marker scanner excludes it too), the quote's
marker becomes literal text. Export then has no citation, but WrOS still says *Quote inserted.*
Before saving the source, check the marker would be found in its new place: run
`grimoire_core::citations::markers` (or whatever export uses) on the draft as it would be after
insertion. If it wouldn't be, stop and tell the writer to move the cursor out of code. Test it.

## 6. The save-failure test checks the wrong failure (CodeRabbit)

`epub_quote_rejects_stale_target_stale_source_and_preserves_draft_on_save_failure` makes
`sources.json` a directory, so `Snapshot::open` fails before the save is reached. Make the
snapshot open fine and `Snapshot::save` fail (the reviewer suggests a validly named parked Drive
source file beside `sources.json`; use whatever makes `save` itself refuse). Assert the save's
error and the untouched draft.

## 7. Smaller ones

- Preview wrapping (`quote.rs` ~729): a long token after other words isn't split, so drawing
  truncates it. Apply long-token wrapping after a line break too, and measure with
  `unicode_width` so wide characters aren't clipped.
- Preview scroll (`quote.rs` ~829): drawing clamps a copy of `quote.scroll` but keys change the
  unclamped value, so at the bottom Down twice then Up does nothing visible. Share the limit.
- Width-only reflow (`quote.rs` ~1087, reader `reader.rs` ~246-257 and ~924-938): shrinking the
  terminal while the preview is open reloads the reader, which clears the selection, so Enter is
  refused. Keep the logical selection across width-only reloads; real navigation still clears
  it. This touches the reader: keep it to that one hook and say exactly what changed.
- Help (`40-read-an-epub.md` ~46-48): say **Space** toggles *Author named in my sentence* (Left
  and Right don't). Say what Backspace and Delete each do in the locator field. Check the code
  first and describe what it actually does.

## Off limits

Same as round 45: the reader, locator and citations logic beyond the small hooks named above;
the lock, start-up, updater and anything under `nixos/`; `Cargo.lock` (no new crates). If a fix
needs a product decision, stop and say so instead of choosing.

## Checks

`bash ../neon-prompts/neon-check.sh . rust`, then `app` and `gates`, with GC between, as in your
NEON_SETUP. Run the bar test by name as well. Report each result.

## Return

`git format-patch 8df289ac`, and `WrOS-Neon-result-r47.zip` with the patches, `NEON_REPORT.md`
(one section per numbered point: what you found, what you changed, the tests) and the check logs.
Offer it as a download here and paste `NEON_REPORT.md` in the chat.
