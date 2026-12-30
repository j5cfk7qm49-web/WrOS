DUET REPORT 20

# Playing a writer at random

Played on `claude/rc37-draft` at `74b45979`. The tests are on `duet/play-writer` at `817abf27`, and only test files were added there (two lines in `src/ui_tests.rs` call them). I didn't change the code. The app uses all the code that failed here today.

## In short

- **No scene, paragraph or whole word was lost for good.** One cut takes three letters with it, and Undo brings them back.
- **24 faults, each with a failing test.** One closes the app, one stops all saving, and one makes a paragraph vanish into the next.
- **354,000 rounds** were played: 42,000 on the whole desk with 40 steps each, 200,000 on one page alone, 112,000 with exports.
- **I broke the code on purpose in 42 places** and put each one back. The player caught all 42.
- The Export, Import and New project boxes weren't clicked at random. The mouse, PDF and dragging weren't tried.

## The ones to fix first

### 1. A poem on the right closes the app

**What a writer sees.** A poem or quotation is set to the right, with an empty line between two verses. *Export* closes WrOS with "WrOS hit a bug and closed". The words are safe.

**To see it.** `exporting_a_poem_on_the_right_leaves_the_desk_open` and `a_poem_on_the_right_can_have_a_gap`. Exports seed 101.

**How I'd fix it.** `signs` in `export.rs` (line 1561) skips two signs, but the line is trimmed to a single `>` there. Skip what is there.

### 2. A scene moved beside an open one stops the saving

**What a writer sees.** Two chapters each have a scene called *Scene One*. One is on the page and the other in the second pane. The first is moved into the other's chapter. From then on the bar says "saving paused", for every scene, until WrOS is closed. After the next start the words are offered back. Hiding the second pane doesn't help.

**To see it.** `a_scene_that_is_moved_beside_an_open_one_is_still_saved`. Desk seeds 5138 and 6511.

```text
opens the Scene One of chapter two in the second pane
opens the Scene One of chapter one
moves it down into chapter two      <- each scene now has the other pane's old file name
types a word
```

**How I'd fix it.** `ensure_document_claims` in `documents.rs` claims the panes' names one after the other, so the first meets the second's old name. Let go of both names first, then claim both.

### 3. A cut inside a number

**What a writer sees.** A paragraph begins with a year, `1851. The lamp`. They select from the paragraph above to after the `185` and cut. `1. ` is gone too, because what's left looked like the sign of a list. Undo gives it back.

**To see it.** `a_cut_that_ends_inside_a_number_keeps_the_rest_of_it`. Page seed 81331.

**How I'd fix it.** In `cut_clean`, protect the number in what's left of the second paragraph before the two are joined.

### 4. A backslash that's typed joins two paragraphs

**What a writer sees.** They type `\`, as in "either\or". It isn't on the page. It goes to the end of the line, and the next paragraph becomes part of this one.

**To see it.** `a_backslash_that_is_typed_stays`.

**How I'd fix it.** Write a typed backslash as `\\`, as other signs are written that mean something.

### 5. A replaced word comes back

**What a writer sees.** They replace a word in the whole project and press Ctrl-Z: all is as before. They press Ctrl-Z once more to go further back, and the new word is in the open scene again, and only there.

**To see it.** `undoing_on_after_a_replacement_never_brings_it_back`. Desk seeds 11023 and 20863.

**How I'd fix it.** `swap_replaced` writes the old text into the page as a new change, which the page can undo. Take the page's own step back instead.

### 6. Source turns words into code

**What a writer sees.** The scene has the line `24. December was cold.` In Source they type a word before it, and close Source. On the page the whole paragraph is a piece of code, with signs in it. An empty line of a quotation does the same, without a change to it.

**To see it.** `words_typed_before_a_date_in_source_stay_words` (seeds 219, 3317) and `an_empty_quotation_stays_one` (seed 408).

**How I'd fix it.** In `typst_text.rs`, read `\24.` in the middle of a line as the words it stands for, and an empty `#quote` as an empty quotation.

### 7. Scenes that stand in the wrong place

Three ways, and no words are lost in any of them:

| What a writer does | What they see | Test and seed | How I'd fix it |
|---|---|---|---|
| Deletes a scene, renames or moves its chapter, brings the scene back | A second chapter with the old name, with that scene in it | `a_scene_comes_back_to_its_chapter_wherever_that_is`, 62 | Let the Trash's record follow the chapter |
| Brings a scene back, undoes that, brings it back again | The scene stands outside every chapter | `a_scene_that_is_brought_back_twice_is_in_its_chapter`, 21740 | Write the record again when Undo puts it in the Trash |
| Brings a scene back after a new one took its number, then renames one of them | The renamed scene jumps past the other | `a_new_name_moves_nothing`, 0 | Give it a free number when it comes back |

### 8. The search misses words that are there

**What a writer sees.** "Kestrel sailed" isn't found when *Kestrel* is in italics. "Once" isn't found when only its first letter is bold. A word right after ❤️, without a space, isn't found either. *Replace* leaves them out too.

**To see it.** `the_search_finds_what_the_page_shows` (seeds 11, 83) and `the_search_finds_a_word_after_a_sign` (seed 7672).

**How I'd fix it.** Search in the words as the page shows them. For the heart, `is_word` in `search.rs` takes the invisible sign after it for a letter.

## Headings, lists and signs on the page

All in `play_writer_faults.rs`, on the page as it is when WrOS is new. The words stay, but a sign shows, or a heading isn't one.

| What a writer does | What they see | Test |
|---|---|---|
| Picks *Large heading* on an empty line, then types the title | `# The storm` as words, and in every export | `a_heading_is_made_before_its_words` |
| Selects a heading's words and types others | The same | `a_heading_can_be_written_again` |
| Cuts from a paragraph to the end of the heading below | `# ` stays in the paragraph | `what_is_cut_leaves_no_signs_behind` |
| Copies a word from a heading, an item or a quotation | Its sign is pasted as words | `a_word_from_a_heading_is_pasted_as_a_word` |
| Cuts a heading alone and pastes it on an empty line | Words with a sign | `a_heading_that_is_pasted_alone_is_one` |
| Copies a paragraph above a heading with `Ctrl-Shift-↓`, pastes it before another | The other paragraph is a heading now | `what_is_copied_stops_before_the_next_heading` |
| Has an empty item, and deletes the empty line under it | `2. ` as words | `an_empty_item_stays_one` |
| Presses `Shift-Enter` after a scene break | A backslash | `a_scene_break_shows_no_backslash` |
| Joins two lines to "1. one", and presses `Enter` after the 1 | One paragraph with a line break, not two (seed 26002) | `enter_after_a_protected_number_parts_the_paragraph` |

**How I'd fix them.** The first five have one root: a heading, item or quotation without words counts as words. Let an empty one keep its form, and let copy and paste carry the form beside the words, not as signs in them.

## Exports and import

| What a writer sees | Test and seed | How I'd fix it |
|---|---|---|
| Word prints `{.right}` when a line after `Shift-Enter` is set to the right | `word_shows_no_sign_after_a_line_break`, 14, 77 | Read the sign of a side on such a line too |
| In a scene with a footnote, a paragraph that ends with two spaces is one with the next in Word | `two_spaces_at_the_end_of_a_paragraph_join_nothing_in_word`, 244 | Trim each line before the footnote export reads it |
| A centered line, sent out as Markdown and brought back in, has `<div align="center">` as words around it | `a_line_in_the_middle_comes_back_without_signs`, 78 | Read WrOS's own tags in the import |

Apart from these, every word came out in its order in Word, EPUB, Markdown and Typst, and came back from Word and Markdown. In 100,000 rounds, 28 were flagged, all with odd lines like `3. * * * and words`, an empty centered line that comes back as `&nbsp;`, or a backslash before a comment.

## What was played

| | Rounds | Flagged | What was in them |
|---|---|---|---|
| Whole desk | 42,000 | 922, and 798 of them were one mistake of mine | The rest: faults above that weren't gone round yet, and gaps in my player |
| One page alone | 200,000 | about 375 | The same, and italics cut in the middle of a word |
| Exports | 112,000 | 40 | See above |

I looked at the shortest round of every kind that was flagged, not at every round. The player goes round the known faults, so that it finds others. `WROS_PLAY_STRAIGHT=1` turns that off, and `WROS_PLAY_SEED=<n>` plays one round. After a fix, take its `detour()` out.

**What was checked after every step:** the outline and all words in the app against a small model beside it, the page, what's drawn on the screen, the files on disk read fresh (in half the rounds at each step, in the others at each save), and the search. At the end of a round: the notes in Brain, everything after closing and opening again, and in one round of five the project file.

**The new list rule held.** A list begins only with `1. `, dates stay words, and no number changed in a paragraph that nobody touched.

## Broken on purpose

Each was broken in a copy, played, and put back. The number says in how many of the first 40 rounds the player saw it (100 for the exports). Nothing was flagged in the same rounds without a break.

- **Page:** typing an accent 12, sign of a list 24, Enter 5, Shift-Enter 4, Backspace 2, delete a word 2, copy 4, cut 8, paste 27, paste from another program 24, bold and italics 4, the other entries of *Format* 21, Undo 16, Redo 5, comment 16, footnote 9.
- **Outline:** open another scene 33, new scene 18, new chapter 15, rename 5, move 4, Trash 11, bring back 8, undo there 1, redo there 1 of 120.
- **Desk:** save 8, close and open 8, older version 2, Source 4, second pane 9, a scene beside the page 2, replace a word 2, switch project 17, search 4, note in Brain 5, project file 5.
- **Exports, of 100:** Word 22, EPUB 18, Markdown 22, Typst 23, Word back in 87, Markdown back in 22.

Splitting and joining scenes are played as a cut, a new scene and a paste, so they're covered by those three.

## Questions, not faults

- **One pasted line `# Title` stays words, and several pasted lines become headings.** Is that meant? My pick: treat both the same.
- **A chapter called "Rain." is called "Rain" after it's made.** Points, other punctuation and emoji fall out of the names of chapters and parts. My pick: keep the typed name, as scenes do.
- **A footnote stops a scene with a list from going out as Word or EPUB,** with a message. `docs/EPUB_FOOTNOTES.md` says so. My pick: lift it some day, because lists and notes are common together.
- **EPUB can't be brought in as a project,** only as a book to read. So I compared the words in the EPUB itself.

## What I didn't try

- The boxes for Export, Import and New project in random order. What they call was played, not the boxes.
- Mouse clicks, dragging in the outline, the corkboard.
- PDF and the paperback.
- An older version that had another title.
- Two computers, a real terminal, a real Google Drive.

## Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` pass.
- `cargo test --workspace --locked`, without `wros-greeter`, which can't be linked here (no PAM library): the 25 tests of this job fail, as they should. 23 others can't pass on this machine, because it has no WordNet, no Python runtime for the prose checks, no PDF library and no `wayland-scanner`. All the rest pass. I ran the tests about unreadable files as an ordinary user, because as root they fail.
- The three players run in the normal test suite in about a second each, with 300 pages, 12 desks and 40 exports.
- 25 of the 30 commits name an AI model in their last line, against Alan's rule. I noticed late, and didn't rewrite what was pushed. Squash them when the tests are taken over.
