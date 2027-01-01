DUET REPORT 25

**12 real faults, each with a test that fails on `55c17f56`.** None of them loses words. 3 of them are in RC36 too. The tests are on `duet/long-runs`, one commit for each fault. Only test files are changed there, and the faults aren't marked `ignored`, so that branch is red.

# Long runs of the random writer, and power cuts

Start with 1, 11 and 12. A writer meets those in ordinary work. The stars that 1 leaves are words from then on.

| | Test | What the writer sees | RC36 |
|---|---|---|---|
| 1 | `long_runs::a_word_typed_before_italics_leaves_them_italics` | "She went aboard the *Mary Rose* again." They put the cursor before the name and type `old` and a space. The name isn't in italics any more, and has stars around it: `*Mary Rose*`. The stars are words now, so they stay after closing and opening the scene. The same with bold. It takes two words or more in italics or bold. Undo brings them back. | no |
| 2 | `long_runs::an_emptied_first_line_in_the_middle_shows_no_backslash` | A centred dedication of two lines, with `Shift-Enter` between them. They take away the words of the first line to write others. A `\` stands there. If they choose bold now, only the first letter they type is bold. A list item right below can become part of the paragraph. | no |
| 3 | `long_runs::a_cut_into_a_heading_of_signs_leaves_no_sign_of_it` | They cut from the end of a paragraph into the heading or item below it, and only signs are left there, as in `Part ***`. The line then reads `The lamp# ***`. It's close to the one you know, where a heading beginning with a dash becomes words. | no |
| 4 | `long_runs::a_line_that_ends_in_an_open_quote_can_be_made_bold` | A line has a word in italics and ends in a quote or bracket that was just opened, right behind a word, a dash or Chinese text: `*Ada* said—“`. They choose the whole line and press the key for bold. Nothing happens. | no |
| 5 | `long_runs::rubbing_out_back_to_a_quote_leaves_the_bold_before_it` | `*Ada **really** said “No*`. They rub out `No`, back to the quote. "really" isn't bold any more. | no |
| 6 | `long_runs::an_empty_item_shows_no_backslash_when_the_line_above_it_goes` | Inside a paragraph is a list item, heading or quotation with nothing in it but its line break. They empty the line above it, and a `\` stands in the item. Rare. | no |
| 7 | `long_runs::a_cut_out_of_an_item_of_signs_leaves_the_cursor_there` | A list item begins with signs, as in `• * * oil`. They cut from its words into the line below and type on. The new words land two letters further along: `* * , lampsand lamps`. Rare. | no |
| 8 | `ui_tests::long_runs::a_scene_comes_back_to_its_chapter_when_that_came_back_first` | They delete a scene, and later the part it was in. They bring back the chapter out of that part, and then the scene. The scene isn't in its chapter: a second part and a second chapter with the same names are made for it. All words are there. | yes |
| 9 | `ui_tests::long_runs::a_moved_project_is_found_when_its_disk_has_another_number` | They move a project to the projects folder and the power goes at that moment. WrOS starts with a new, empty project called *Grimoire*. Theirs is whole, in the projects folder, and they have to open it from there. Only when the disk has another number after the restart, see below. | yes, and there with any disk |
| 10 | `ui_tests::stop_anywhere::a_scene_whose_new_name_stops_on_a_network_drive_stays_in_its_chapter` | The project is on a network drive. The power goes while a scene gets another name. At the next start the scene isn't in its chapter: it's in the Trash, whole. WrOS says "a save was cut off · 1 version kept in the scene's history, or the Trash if it's gone". | no |
| 11 | `long_runs::words_chosen_with_the_dash_before_them_can_be_made_bold` | "He stopped—no, he ran." They choose `—no` and press the key for bold or italics. Nothing happens, and nothing says why. The same with a hyphen or a colon right behind a word, and with any of these, an emoji or a comment right behind a footnote. With `no` alone it works. | its stars show |
| 12 | `ui_tests::long_runs::the_first_chapter_beside_loose_scenes_is_in_the_manuscript` | The manuscript has only scenes, and no chapter. They press `c` on a scene and type a name. WrOS says "made 01-Rain · n adds a scene to it", and no chapter appears. | yes, by reading |

1 to 7 and 11 are about the page with its signs hidden, which RC36 doesn't have. For 11 it types the stars around `—no`, and as I read Markdown's rules they don't count there either. For 8 I ran the same steps on `de81cfac`. For 9 I read its code: it keeps no note of the move at all, which is fault 1 of report 21.

## Where each one is

1. `clean::insert` and `clean::protect` in `crates/grimoire-core/src/clean.rs`. After the `d` of `old` the text is `old*Mary Rose*`, and stars in the middle of a word aren't italics, so the page shows them. That passes by with the space, but the space protects the stars as if they had been typed: `old \*Mary Rose\*`. With one word in italics it goes well. In 100,000 rounds I looked for stars that nobody typed, and about 800 had some, nearly all from this.
2. The `\` of a line break needs words before it. Without `{.center}` the page knows such a line and hides the sign. With it, it doesn't.
3. `clean::join`. What is left is read as a whole line, and `# ***` counts as words there, sign and all.
4. `clean::style`. The new stars would stand right behind an opening quote, where they can't close. It gives up on the whole line, where it could leave the quote out.
5. `clean::delete`, with the same cause as 4.
6. As 2, for an item that is drawn into a paragraph.
7. `clean::join` again, with the line in front: `* * ` read alone is a scene break and not an item, so the cursor counts the two letters of `• ` as well. Out of a heading, the `#` ends up in the words, as in 3.
8. `restore_with_moves` in `crates/grimoire-core/src/project.rs`. The Trash knows the scene's place as a path, `01-Part-One/01-Rain`. The chapter has another path by then, and nothing tells the scene. Your fix for a chapter that moved or got another name covers chapters in the book, and not one that came out of the Trash.
9. `books::last` in `src/books.rs:69`. The note about the move (`state.move.json`) counts only if the folder has the same device and inode number as before. The inode number stays, the device number doesn't have to: it can change with a USB disk, a second disk or btrfs. Found with a real cut: at one of the 41 stops the disk came back with another number, and then again on purpose, at stops 26, 27 and 28 each time. With the same number all three are right. On a WrOS laptop with one disk I'd expect the number to stay the same, but I haven't tried one. exFAT makes up its inode numbers too, as fault 4 of report 26 says.
10. `claim_by_hand` in `crates/grimoire-core/src/atomic.rs:917`. It's what is left of fault 2 of report 21. Saving and moving are right now, because a move leaves a note of where the scene goes. A new name takes the same way without that note, as its file isn't called `.grimoire-moving-…`. So the next start takes the hidden file for a cut-off save. RC36 gives a new name in one step.
11. `clean::style` again, at the other end: stars can't open between a word and a dash. It leaves signs out in some places already, like the comma and space of `, no`. Behind a footnote they could open, as its `]` is a sign too.
12. `plan` in `crates/grimoire-core/src/create.rs`, where `c` makes a chapter beside the selected one: `parent_dir(&p.nodes[f].path, &ms)`. With only scenes in it, the manuscript itself counts as the chapter they are in. So the new folder is made beside `manuscript/`, in the project's own folder. With one chapter or part in the manuscript it goes well. I haven't looked at `N` in the notes, which has the same line.

## For you to decide: chapters on a network drive

Not counted, because the code says so on purpose, and nothing is lost. **On a drive like NFS, WrOS refuses to rename, move, delete or bring back a chapter or a part.** No power cut is needed. RC36 could do all four. Converting a project, moving it home and bringing one back from Drive are refused there too, like the *Replace* on your list.

- `claim_by_hand` gives up on folders with "This drive cannot move a folder safely."
- The writer doesn't get to read that for three of the four. They see "couldn't rename it: renaming /home/…/01-Harbour", and nothing about the drive. `src/app.rs:5297` shows only the outer half of the message.
- I'd allow it for a chapter, as RC36 did: look right before whether the name is free, and leave a note of it, as a scene's move does.

## How much ran

Built with the debug checks on.

| | Rounds | Result |
|---|---|---|
| The page | 150,000 to 2,354,000, and on to 2,400,000 with the last version of the tool | about 370 rounds with a fault. I looked at the shortest way to each. They are 1 to 7, the five you know, and the slips of the tool below |
| The page, looking for stars and backslashes nobody typed | 154,000 to 254,000 | 934 rounds, nearly all of them 1 |
| The whole desk | 5,000 to 60,000 | 46 rounds with a fault. I looked at the shortest way to each. They are 8, 11, 12 and the slips of the tool, and two about a piece of Typst, see below |

### Stops

`stop.py` with all 19 kinds of work it knows, and every call of each.

| Drive | `kill` | `torn` | `power` | `cut` | `disk` |
|---|---|---|---|---|---|
| an ordinary disk (ext4), 19 of 19 | 3,256 | 480 | 1,479 | 3,245 | 2,280 |
| like exFAT, 19 of 19 | 3,572 | 511 | 1,500 | - | - |
| like NFS, 19 of 19 | 3,730 | 367 | 1,348 | - | - |
| plain, that can do none of it, 19 of 19 | 4,606 | 536 | 1,020 | - | - |

On NFS and plain drives some works end in a refusal, as above, so their stops are on the way to it. `disk` had 120 sizes for each work. Together 27,930 stops. **No words were lost at any of them**, and nothing that WrOS had called saved was missing. Only 9 and 10 left something wrong in the project right afterwards.

Done a second time after the stop, some works leave one thing too many. I take these for known, from report 21 or your list:

- bringing a project back from Drive makes *The Lamp 2*, and bringing notes back makes a second *Commonplace from Google Drive*
- importing a draft or a project again, when the first one was finished already, makes a second one
- repeating a finished *Replace* sets one more copy aside
- copying a note back in Brain again makes the note twice
- a restore of notes that was cut off leaves a hidden folder in Documents (`.Notes again.restore-staging-…`), which only takes up room

## Who was wrong: the tool

18 corrections, each in a commit of its own with the reason. In all of them the page or the desk was right.

| Commit | What the tool did wrong |
|---|---|
| `9b615330` | The empty line that `Enter` puts above an item inside a centred paragraph was wanted on the left. It's set as the paragraph is. |
| `38ea19c0` | A bullet before three stars, or a heading of two, is a scene break for the whole app. The tool looked only at the words behind the sign. |
| `68db620a` | Words pasted into half a word in italics settle that half too. The tool held on to the old look, which no stars can say. |
| `6b0e73d7` | A line break pasted as a sign is a backslash. The tool left it out of its comparison. |
| `b0381911` | `Delete` on an empty line before an empty item joins the two, and the item is left. |
| `ffa9dc83` | A dash pasted on an empty line between two line breaks stays a dash on purpose, as does a dash in italics. The tool made an item of it. |
| `6a2c8b50` | A list pasted behind a line break is words there. The tool still held it for a list. |
| `339742fa` | A footnote pasted into a comment is its sign in words. The tool wanted a footnote. |
| `91b3d7e7` | After a replacement was undone, `Ctrl-Z` is about the page again. The tool undid the outline. |
| `450369f8` | The desk says how many scenes an undone replacement left alone, and not which. The tool took it for all of them. |
| `08847331` | A chapter in the Trash was looked for in the part it was in first, not in the last one. |
| `adc16448` | A project file can still be closing for a moment. The app waits, and the tool looked once. |
| `7f817b8a` | Undo that only takes back the line break at the end of a file is a step of its own. The tool jumped further back. |
| `dcfe7fa9` | A scene that wasn't open when a word was replaced begins with the new word, as far as its own undo goes. |
| `a348731c` | `n` on a scene that stands beside chapters makes the new one in a chapter, on purpose. |
| `3552211f` | A part that was made again for one scene is the home of the others too. |
| `2d4ceff9` | There are no comments in a piece of Typst. |
| `e4297508` | In `stop.py`: on a drive without a careful rename the old scene is moved away and a new one is written in its place. Cut off there, the tool put the old words back in the new file, and said that saved words were lost. No disk does that. With the file empty, cut short or whole, WrOS brings the scene back right. |

`WROS_PLAY_TEXT=1` is new: it shows the text with its signs after each step of the shortest way. `WROS_PLAY_STRAY=1` is new too: stars and backslashes that nobody typed are faults then. It's off unless asked for, and worth turning on once 1 is fixed.

## Seen, not counted

None of these has a test.

- **A lone space copied** out of the line `• * * *` is empty when it's pasted.
- **A cut that takes the first line of a piece of Typst with it** shows the rest as another kind of paragraph (desk, seeds 33595 and 53542). Both times undo had stopped in the middle of something typed in the source. I left it, and it may as well be the tool.
- **A scene split off a loose scene** that stands beside chapters goes into the last chapter there, and not below the scene it came from. `create.rs` does that on purpose, because a loose scene would change what the folder is. Somebody who splits such a scene may look for the other half.

## What I didn't check

- No real USB stick, network drive or laptop. `exfat`, `nfs` and `plain` are imitated by the tool: it answers as such a drive would. The stick isn't taken out and put back in.
- For faults that come up often, I looked at the shortest way to each round, and not at every step of it. A rare fault can hide behind a common one in the same round.
- RC36 wasn't played by the random writer. Its page is another one.

## Checks

On `duet/long-runs` at `77f47960`:

- `cargo fmt --all --check` and `cargo clippy --tests -- -D warnings` for `grimoire-core` and `grimoire-tui`: clean.
- The 12 new tests fail, each for its fault. The older tests in `stop_anywhere.rs` pass, and so do the two random writers with the rounds they play by default.
- **Not run:** the rest of the workspace's tests.
