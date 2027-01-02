DUET REPORT 30, part 2

**7 real faults, each with a test that fails on `b3c5de9b`. None of them loses words.** Start with 4: a scene with a footnote and someone who says "F*ck this sh*t" is enough, and the printed book has "Fck this sht". Then 2, where a scene made today is enough. Both are in RC36 too. 5 to 7 are about single signs. The tests are on `duet/long-runs-2`, one commit for each fault, and only test files are changed there.

# Stops, the app player, the page from 150,000 to 400,000, and exports from 400,000 to 1,000,000

Whole parts and chapters can be renamed, moved, deleted and brought back on a network drive again, and no stop in the middle of that left anything wrong.

| | Test | What the writer sees | RC36 |
|---|---|---|---|
| 1 | `long_runs::lines_pasted_into_a_note_in_bold_stay_bold` | A paragraph in bold or italics has a private note in it: `**Ada left. %%ask Bo%% It rained.**` They paste two lines into the note. The stars show at the start of the first line and at the end of the second, and neither line is in bold any more. The same with one line break pasted there. Enter at the same place goes well. Rare. | no |
| 2 | `ui_tests::long_runs::a_replacement_is_undone_in_a_scene_made_today` | They make a scene, write in it, and replace a word in the whole project. Then they make another scene. `Ctrl-Z` in the outline takes that scene back, and then says "undid: replace … (1 scene changed since, left as it is)". Nobody changed it, and the new word stays in that scene only. The same in an older scene that begins with an empty line, and there `Ctrl-Y` leaves it out too. | yes |
| 3 | `ui_tests::long_runs::a_scene_comes_back_to_its_part_when_its_chapter_was_there_for_a_moment` | They delete a scene, and then the part it was in. They bring back the chapter out of that part and undo that. Then they bring back the scene. It stands in a chapter outside every part. Without the two steps in between, its part is made for it again too. Rare. | no, it's right there |
| 4 | `play_exports_faults::stars_that_are_words_stay_words_beside_a_footnote` | "F*ck this sh*t," someone says, or a room is 3*4 feet and the next one 5*6. On the page the stars are words. When the scene has a footnote anywhere, Word and the EPUB leave both stars out and set everything between them in italics, over the end of a paragraph too. If that next paragraph stands in the middle or on the right, `{.right}` is printed as words. Two single backticks in two paragraphs make one paragraph of both. Without a footnote everything is right, and the scene itself is never changed. | yes, and there without a footnote too |
| 5 | `long_runs::a_bold_line_that_begins_with_a_dot_is_no_item_when_joined` | A paragraph is in bold or italics as a whole and begins with a dot, `**• oil**`, as in a file from another program. The dot is one of its words. They join the next paragraph to it, which is in bold too, with Backspace or Delete. The paragraph is an item of a list from then on. Rare. | no |
| 6 | `play_exports_faults::a_heading_keeps_its_last_number_sign` | A heading ends in a number sign with a space before it: `Apartment #`. The page shows it. In Word, the EPUB and Markdown it's gone. `C#` stays. Rare. | yes |
| 7 | `play_exports_faults::a_heading_of_two_lines_has_no_backslash_in_markdown` | A heading has two lines, with `Shift-Enter` between them. In the Markdown file it reads `### Tide\`, and the second line is an ordinary paragraph below it. Brought back in, the scene is called `Tide\`. Word and the EPUB are right. | has no such line break |

2, 3, 4 and 6 ran with the same steps or the same scene on `v0.1.0-rc36`: 2, 4 and 6 fail there, 3 passes. 4 already fails there at its first scene, before the footnote. 1 and 5 are about the page with its signs hidden, which RC36 doesn't have.

## Where each one is

Line numbers are those of `b3c5de9b`.

1. `clean::paste_into_note` in `crates/grimoire-core/src/clean.rs:1484`. Every line gets `%%` of its own, but the stars around the note aren't closed on the first line and opened again on the next: `**Ada left. %%ask Nell%%` and `%%or Cy Bo%% It rained.**`. Enter does that in the same place.
2. `src/app.rs:5765`, where the project has been read again: `self.editor.text() != self.project.nodes[i].body`. The page has `It sank.` and the file ends with a line break, so the two differ, and `set_text` puts one more step into the scene's undo. `adopt_project_replace` (`crates/grimoire-core/src/editor.rs:592`) then finds its own step, but not as the last one, and takes that for a change by the writer. `same_words` a little further on already leaves the line break out. `update_document_editor` in `src/app/documents.rs:204` compares in the same way. With an empty line at the start, `split_frontmatter` drops it when the file is read, and then the words differ for `swap_replaced` as well.
3. `follow_origins` in `crates/grimoire-core/src/project.rs`. When the chapter comes back from the Trash, the scene's home in `.origins` follows it to its new place. When that is undone, the chapter goes back into the Trash, and the scene's home stays where the chapter was. RC36 has no such step, so I take it that it came with the fix for fault 8 of report 25.
4. `with_scene` in `crates/grimoire-core/src/export/footnote_source.rs:299`. A scene without a footnote is read line by line, by the page's rules. One with a footnote goes through a Markdown reader as a whole, and there `F*ck … sh*t` is italics, and lines that follow each other are one paragraph. `{.right}` is only taken for a sign at the start of a piece of text, and inside such italics it isn't at one. Fixed cases of the same reader are `two_spaces_at_the_end_of_a_paragraph_join_nothing_in_word` and its neighbours. The MLA paper (`export/mla.rs`) reads such events too. I haven't tried it, nor the PDF.
5. `join_read` in `crates/grimoire-core/src/clean.rs:1761`. It builds the line again and puts the stars behind the dot: `• **oil and wick**`. Typing, bold and Enter on the same line give `\• **oil …**`, I take it through `protect`. `#` and `>` are looked after in `build`, the dot isn't. I tried it once with `protect(&one, &mut made, kept)` before the cursor is set, and both seeds of the other half, 2602199 and 3903375, were clean. That change is on no branch.
6. `heading` in `crates/grimoire-core/src/prose.rs:640`. It takes `#` at the end for the closing signs of Markdown, so that `## The Door ##` is The Door. That's meant so for files from elsewhere. But the page shows such signs as words and doesn't write `\#` for them.
7. `written`, as `markdown` in `crates/grimoire-core/src/export.rs` uses it. The `\` of a line break goes into the heading as it is. In Markdown a heading ends with its line. In an item or a quotation the same sign is right.

## Seen, not counted

- **Half a word in bold or italics that gets a space.** I looked for stars that nobody typed in 50,000 rounds of the page: 48 had some. In report 25 it was about 930 in 100,000. In all of them half a word, or a word right beside a digit, was in bold or italics, and then a space or another word came inside. By the page's rule such stars are shown.
- **A footnote next to stars that show.** In `**1**2` the stars show, because a digit follows. A footnote put between them makes the 1 bold (seeds 92850 and 135905). And in `no **Ada*`, which only comes from another program, "Ada" is in italics with a star before it. A footnote right before the stars takes the italics away (135087). No words change.
- **Done again after the stop,** two works leave one thing too many, both known from reports 21 and 25: a finished *Replace* of a project sets one more copy aside, and bringing notes back makes a second *Commonplace from Google Drive*. *The Lamp 2* doesn't come up any more.

## Who was wrong: the tool

Corrected, each in a commit of its own on `duet/long-runs-2`:

- `f76359b`, `stop.py`. With `power` on a real disk, a new file can get the number of one that was just deleted. The tool then put the deleted file's words into it, and a scene seemed to be there twice. With a test.
- `fdc50ff`, `player.rs`. In `一_w1_` the search doesn't find `w1`, and it shouldn't: an underscore between two letters belongs to the word (90422).
- `bceff29`, `player.rs`. In `w4’t2` the app takes `w4` for a word, as "Don" in "Don’s", and the player didn't (114772, 134792).

And `bb48c57` adds four kinds of work to `stop.py`: parts that are moved, renamed, deleted and brought back, with chapters that go to another part.

**The model of the page,** `writer/model.rs` and `writer/page.rs`. It was wrong in all ten seeds that were open, and in 2516913 of the other half, by five slips. In each the page shows what a writer would expect:

- `8f226c7`. They cut from the end of a line into the heading or item below it, so that only signs of that one come along, `### - ` or `• **`. Alone that reads as a scene break, and the model kept it as words. Pasted in front of other words it's a heading or an item again, as when it's typed there (3434099, 3539467).
- `7909db3`. Enter over a selection is one press. For a moment the words on both sides of it stand against each other, as `w2` and a bold `7ö`, and the whole has to be bold. The model took that for the look of `w2` if stars showed before. What a side without any stars looked like is known, and it stays so (2634554, 3294330, 2516913).
- `947727f`. In `*w1*2.` the stars show, because only half a word is in italics. A line break comes in the middle. Now `w` is a whole word in italics, and both stars go. The model wanted to keep the one in the second line. It lets it go only if the stars that went are as many as the new italics and bold stand for (2442890, 3040050). In 3040050 two of those stars came in with a paste. On such a page nothing tells them from the others.
- `4e6fcb2`. More lines are pasted into a private note that was never closed, `%%ask Bo`. The app closes it in each line, and the `%%` is out of sight. That is the rule in `what_is_pasted_into_a_note_stays_out_of_the_book`. The model wanted to see the `%%` (106664, 118241).
- `08325bc`. In a block of source the app refuses a heading or an alignment, "this part is source · it stays as it's written". The model gave the line one (111561, 124220).

All 59 tests of `play_writer_faults.rs` pass with them, and fault 5 is still found at both its seeds.

**The check of the exports,** `play_exports.rs`. In each of these I looked at what was exported, and the words are right. The other half has the corrections, and README.md says more about them:

- **Seed 702607**, "words come twice or from nowhere in the EPUB". The footnote says `2n2`. The check takes the last `2n2` out of the text, without spaces. Here that is the number of the second footnote, `2`, and the paragraph after it, `n 22’t19`. So the real note stays and seems to be too much. Not corrected: README.md says why.
- **Seed 942653**, "words are missing or in the wrong place in the EPUB". The text has `o*̈`, an o, a star and then two dots that belong over a letter. `bare` takes the star out after it has joined letters and accents. The EPUB's text goes through `bare` twice, so the second time the dots join the o, and the words it looks for went through once. The same in 553980, 607551 and 632851. Corrected in `ae2f5bd`.
- **Seed 805482**, "words run into each other in Word". `don’t11- - w14` goes out as `don’t11-—w14`, as the spaced dash is meant to. `spaced` makes one dash of those two, and `--` of `- -` in the words it looks for. Corrected in `bf8446d`.
- **Seed 411116**, "words come twice or from nowhere in Markdown brought back in". `w2` and `4.` stand one behind the other, and a scene is called `24.`. Without spaces that title is in `w24.`, over the end of both. `a046b589` looks for a title inside one short paragraph only. Corrected in `9ef5a9a`.
- **Seeds 447016 and 610651**, the same words. Because of fault 7 a scene comes back with the title `1\` or `1.\`. The check takes that title out, looks for the short paragraph `1` further on, finds it in the number of an item, and the letter before that is too much. Once 7 is fixed, these should be gone as well.

A consequence of the rule for an open `%%`, which I don't count because it is meant so: after `He was 100%% sure.` the rest of the line is private already, and paragraphs pasted right behind it on the same line become private too. They are in the scene, and not in the book.

## What ran

### Stops

`stop.py` with every kind of work it knows, 19 as before and the 4 new ones, and every call of each.

| Drive | `kill` | `torn` | `power` |
|---|---|---|---|
| an ordinary disk, 23 of 23 | 3,518 | 503 | 1,867 |
| like exFAT, 23 of 23 | 3,839 | 537 | 1,919 |
| like NFS, 23 of 23 | 4,578 | 419 | 1,882 |
| plain, that can do none of it, 23 of 23 | 6,323 | 739 | 2,378 |

Together 28,502 stops, 1,790 of them on parts. **No words were lost at any of them**, and nothing that WrOS had called saved was missing. The project was whole right afterwards each time. On NFS and plain drives, converting, moving home, bringing back from Drive and replacing a whole project still end in a refusal, as your list says, so their stops are on the way to it.

### The app player

Rounds 80,000 to 150,000, built with the debug checks on, and the whole stretch again after each round of corrections, three times in all. I looked at every round that stood out.

| | First | Player corrected | Model corrected |
|---|---|---|---|
| Fault 1 (117326, 146324) | 2 | 2 | 2 |
| Fault 2 (106873, 123718, 144328) | 3 | 3 | 3 |
| Fault 3 (149051) | 1 | 1 | 1 |
| A footnote next to stars that show (92850, 135087, 135905) | 3 | 3 | 3 |
| Slips of the model (106664, 111561, 118241, 124220) | 4 | 4 | 0 |
| Slips of the player (90422, 114772, 134792) | 3 | 0 | 0 |
| **Together** | **16** | **13** | **9** |

### The page

`play_writer` from 150,000 to 400,000 with the stricter model: 250,000 rounds, **no fault in any of them**. The rounds from 150,000 to 200,000 ran once more with `WROS_PLAY_STRAY=1`, for the stars that nobody typed.

After the corrections of the model I played 150,000 to 400,000 again, and 2,400,000 to 4,000,000, which the other half had played before. In those 1,850,000 rounds two stood out, 2602199 and 3903375. Both are fault 5.

### Exports

`play_exports` from 400,000 to 1,000,000 with the tool at `a046b589`: 600,000 projects out to Word, EPUB, Markdown and Typst, and back in from Word and Markdown. **Fifteen rounds stood out**, and I looked at each.

| | Seeds |
|---|---|
| Fault 4 | 442190, 542481, 639384, 677428, 818044 |
| Fault 6 | 573460 |
| Fault 7, met through a slip of the check | 447016, 610651 |
| Slips of the check alone | 411116, 553980, 607551, 632851, 702607, 805482, 942653 |

The check leaves stars and backslashes out of what it compares, so it finds fault 4 only where `{.center}` or `{.right}` is printed, and 7 only by chance.

### Two rounds of the other half: the "Rub" family

Seeds 2602199 and 3903375 of `play_writer`. **The app is wrong, and it's fault 5 both times.** It isn't fault 5 of report 25: the test for that, `long_runs::rubbing_out_back_to_a_quote_leaves_the_bold_before_it`, passes on `b3c5de9b`. That the bold also takes in the `3` of `❤️3` and `3.` is the page's rule, since stars between two digits don't count.

## What didn't run

- `stop.py` with `cut` and `disk`, which weren't on the list this time.
- The four drives were played on a RAM disk, "an ordinary disk" too. I had begun on a real ext4, and went over when that showed the slip with the numbers. After the correction I didn't go back to ext4 for the whole run.
- A real power cut, a real network drive and a real exFAT stick.
- The player past 150,000.
- Exports to PDF and the MLA paper.

The tests: `cargo test --locked -p grimoire-core --test long_runs --test play_exports_faults` and `cargo test --locked -p grimoire-tui --bin grimoire long_runs`. The other 29 tests in those files pass.
