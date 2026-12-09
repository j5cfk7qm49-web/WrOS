# WrOS, Neon round 51: review fixes for Quote into draft (PR #218)

Round 50 is PR #220. Thank you: the 80 KiB layout ceiling is the most important thing anyone has
found in the EPUB reader so far. The layout fix is your next round. First, PR #218 needs this round
of review fixes before it can merge.

Work on `neon/epub-quote` at `c4174fff` (it has rc36/epub merged in). Commit on top; no rebase.

## Findings (CodeRabbit and Greptile on `4feb3c61`; treat them as claims and check each)

1. **Major, data integrity (`src/app/overlays/sources/quote.rs` ~1295-1298), raised by both reviewers.**
   The marker check uses `citations::markers`, which also sees markers inside `%% ... %%` private
   notes. Two ways a confirmed quote can vanish from the MLA export:
   - the Write cursor is inside a private note, so the quote and its citation are removed with it;
   - the draft has an unmatched `%%` before public text, and the inserted
     `%%wros-locator ...%%` closes it, so export drops the existing paragraph and the quote.
   Before saving the source or editing the draft, check the candidate draft with the *export's own*
   private-note rules (`PreparedCitations::from_raw` or whatever it uses to find notes; reuse it,
   don't copy it). Refuse an insertion whose passage or marker lands in a note, or that changes
   which public text is inside a note. Say why in the message the writer sees, in plain words.
   Chapter locators in ordinary prose must still work. Tests: cursor inside a note; an unmatched
   `%%` before a paragraph; a normal paragraph with a locator, which must still export.
2. **Minor (`quote.rs` ~808): the preview splits a combining mark from its base** at a row end.
   Split long words at grapheme boundaries and measure each grapheme in display cells. Test with
   `a` + U+0301 at the row edge and a wide CJK character at the edge.
3. **Minor (`src/app/read/reader.rs` ~947): Enter during a width-only reflow** rejects the quote
   with "The selection changed" because the reload clears `chapter`. Keep the same-chapter context
   through a width-only reflow, or show that the reader is still loading and let the writer press
   Enter again. Still reject after navigation or a failed load.
4. **Minor (`src/ui_tests.rs` ~14662): the reflow test doesn't reflow.** 120 to 84 columns keeps
   the measure at 76. Resize to 70, assert a reload finished at the new measure, then check the
   selection. Add confirmation with the preview already open (finding 3's case).

## Also

Reply text for each thread: one or two sentences per finding saying what changed and where, or
why a claim is wrong, with evidence. Put them in the report; I post them.

## Off limits

`crates/grimoire-core/src/epub/` (another branch is changing layout), `nixos/`, `os/`, and
`Cargo.lock`.

## Checks

`bash ../neon-prompts/neon-check.sh . rust`, then `app`, then `gates`, with GC between, as in
NEON_SETUP. Report each; if disk stops one, say which and run the closest cargo subset.

## Return

`git format-patch c4174fff`, and `WrOS-Neon-result-r51.zip` with the patches, `NEON_REPORT.md`
(each finding: verdict, change and test; the thread replies) and the check logs. Offer it as a
download here and paste `NEON_REPORT.md` in the chat.
