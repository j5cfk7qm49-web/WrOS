# Outline notes and their places

Outline is your own notebook of notes, separate from the manuscript. It opens
to **Today**. Press `P` for your named pages and `T` to come back to Today.

If WrOS cannot verify the saves needed to recover your notes, it stops opening the library. Keep the whole folder and check your backups before trying to restore it.

## Moving around

Use `↑` and `↓` to choose a note. `→` opens its children and `←` goes back.
`N` starts a new note below the one you chose, and `Enter` edits it. While you
edit, `Enter` or `Ctrl-S` saves and `Esc` cancels.

Tab tucks a note under the one above it. Shift-Tab lifts it out a level.
Shift-Up and Shift-Down change its order. **Edit › New child…** starts a note
at the end of the chosen note's children.

Outline actions wait while a Connections panel or a PDF or EPUB source
editor is open. Save or close what's open first to use them again.

## One note, more than one place

A note can sit in more than one place. It's still one note, so its words and
its children are the same everywhere. Fix a typo in one place and every place
shows the fix.

- **Edit › Place existing item…** (or `Ctrl-K`, then type *Place existing*)
  asks for a note by its title or ID. Leave it empty to use the note you
  chose. Then move to the spot with the arrows and press `Enter`. The note
  goes below the row you picked. Once in a while two rows share the same spot
  after a sync. Then the note goes to the end of the list, and you can move it.
  While you are placing a note, `Ctrl-K` hides **Item locations**,
  **Remove this placement**, and **Delete item everywhere…** until you press
  `Enter` to place or `Esc` to cancel. **Edit** still lists them and rejects
  them with "Finish or cancel placing first."
- `i` opens a note's details beside the list: its fields and tags, what it
  links to, what links to it, and where else it sits. They follow you from
  note to note. A number stands before the first nine things you can open on
  the page: press it, or click its row. `Page Down` and `Page Up` move a long one, and `i` or `Esc`
  closes it. The list stays where it is, and all its keys work as before.
- On a small window, and beside Write, `i` shows the details in place of the
  list. **Edit › Item locations** does that on any window. There you see
  every place a note sits, with the way back to each. Press `1` to `9` to jump to a route on the current page. When there
  are more than 9 routes, `Page Down` and `Page Up` move between pages so you
  can reach and open any route.
  If a route you pick has moved or been removed, the Outline tells you
  and refreshes the locations list.
- If a page sits in two places, a change to its children shows in both. The
  Outline tells you when that happens.

## Taking a note away

- `Delete` takes the note out of this one place, straight away. Its other
  places stay. If it has no other place, it goes to **Unfiled**. `Ctrl-Z`
  puts it back.
- `Shift-Delete` opens **Delete item everywhere…**. It names the note and
  says how many places it sits in before anything goes. `Enter` deletes it
  and `Esc` keeps it. `Enter` with `Ctrl` or `Alt` held does nothing here, and neither do
  `Ctrl-Z` or `Ctrl-Y` while it asks. `Ctrl-Z` brings it back afterwards.
- **Edit › Unfiled** lists notes with no place yet, so nothing gets lost.
  **Edit › Item locations** shows the locations in place of the list, even if `i` opens details beside it.
  **Edit › Remove this placement** does what `Delete` does.

## Your draft is safe

Normal quit saves Outline drafts even if you have unplugged the open project.
If a draft can't be saved when the window closes, its words wait for you in
the project. See *History & recovery*.

A draft remembers the note and the place you started it in. Switch views and
come back, and it's still there. If saving fails, the draft stays open so you
can try again.

If the note changed, moved or was deleted while you were writing, the Outline
asks before it writes. Press `Enter` to save anyway or `Esc` to keep editing.
If it changes again before you press `Enter`, the Outline asks again, so you
never write over something you haven't seen.
If the page you were on went away, you land on the closest page that's still
there.

## Study cards

Write `front :: back` for a card, `front ::: back` for a card in both
directions, or `{{words}}` to hide part of a sentence. For a multi-line
answer, write `front ::` and put each answer line in a child note.

- **Make card…** (`Shift-C`, **Edit › Make card…**, or `Ctrl-K`) starts a new
  card linked to the selected note without changing that note. On a PDF or EPUB
  capture, it pre-fills a clean prompt with the quote and shows a live card
  count as you type. If the quote contains `::`, WrOS spaces it to `: :` in the
  prompt so it stays part of the front of the card, while the source note stays
  unchanged. Saving places the new card right after the source note in
  an outline, or under Today when you start from Unfiled or search. Like a note
  draft, a card draft stays open across view switches and day changes, and saves
  when you quit (or closes cleanly if left blank).
  Pasting into a card draft turns line breaks and tabs into spaces and
  drops control characters.
- PDF and EPUB captures stay out of Study when you edit the note and keep
  its source record. Saving a correction also clears cards made from the
  quote by older versions. Use **Make card…** to study it separately.
- Open **Study** (`Super+4`) to review due cards. Press `Enter` or `Space` to
  reveal the answer, `0` to `5` to grade it, `F` to filter by a `#tag` or saved
  search, `↑` and `↓` to scroll, `R` to refresh, and `Esc` for the menu.
- If it's been more than 60 days since you last graded a card, Study shows
  today's date and asks if it's right before it saves the grade. Before your
  first grade, it goes by the last note you saved before WrOS last opened
  Commonplace. Press `Y` to
  save it. Press `N` if the date is wrong, then set it in **Settings › System
  › Date and time**. A card graded on the wrong day can stay hidden for a long
  time.
- A card placed in more than one outline shows up once in Study and grades
  once. Child-supplied answers follow the live child order. Deleted cards hide
  from Study until you restore them, keeping their review history.
- If two devices edited the same card, Study shows the competing versions
  numbered `1` to `9` with their device and time. For more versions,
  press `]` for the next page or `[` for the previous page. Press a number to
  load a version into the draft, `E` to edit freely, or `S` to set the conflict
  aside for this session so you can keep studying other ready cards. Press `S`
  again to bring back set-aside conflicts that match your current filter, or
  clear or change the filter with `F` to reach the others. A blank no-cards
  option can be saved directly. If every saved version has no cards, saving
  edited conflict text keeps the item card-free, even if the text uses card
  syntax. Press `Enter` or `Ctrl-S` to save the conflict first. To add a card
  for it after saving, select the note in Outline and use **Make card…**
  (`Shift-C` or **Edit › Make card…**), which creates a separate linked card
  and leaves the note card-free. If
  newer versions arrive while the list is open and you return to Study or
  press `Enter` or `Ctrl-S`, Study reloads them instead of saving over them,
  keeping your draft
  (`E` to edit) and any unchanged no-cards pick. If the version you had
  picked was replaced, your draft text stays, and the hint line shows what
  you can do. When it offers **B Rebuild cards**, pick a fresh version
  (`1`-`9`) or press `B` to save your draft and rebuild the cards from it
  (if you're still editing, press `Esc` first). If every saved version has
  no cards, the item stays card-free. If the hint doesn't
  offer `B`, press `E` and save your draft as usual. If Study kept your
  unchanged blank draft when a no-cards version was replaced, `B` can
  save it. If Study refuses a blank draft, add text or pick a fresh
  version. Setting a conflict aside
  drops its draft. If newer versions arrive while it is set aside, Study
  shows them in a new, empty draft. Grading a conflicted card waits
  until the conflict is resolved, and prior reviews stay attached.
- A cancelled, incomplete, truncated or stale search cannot start a Study
  session. Finish a complete search first.

## Exporting to Markdown

PDF and EPUB captures include your note, the quoted text and a readable source citation. WrOS leaves out the internal source record. If the destination moves inside your project or Commonplace while the export is being prepared, the export stops.

Choose **File › Export Commonplace… › Markdown files** while Outline, read or Study is showing (or with the Commonplace side pane open), or open **Find anything** (`Ctrl-K`) from anywhere and choose **Export Markdown…**.

WrOS pre-fills the destination box with `~/Documents/Copies/Commonplace-markdown-YYYY-MM-DD`, which you can edit before pressing `Enter`; `Esc` closes the box without exporting. The Markdown files land in a numbered folder inside it, such as `export-0001`, and the status line shows that folder when the export finishes. If that folder holds an earlier Markdown export, WrOS asks before replacing it (`Enter` replaces it, `Esc` keeps it), and replaces only the export: a file you saved beside the numbered export folders stays, while anything saved inside an older numbered export folder is removed with it. Now and then an older folder stays. If something was still reading it, a later export removes it. If WrOS had to put another program's `LATEST.txt` in there to save it, WrOS leaves it for you. It asks too when an interrupted export left an earlier one set aside next to that folder. If another export is saved to that folder after you choose it, the new export stops, keeps that one, and asks again. A folder that holds anything else, or a `LATEST.txt` WrOS did not write, is refused, so your own files are never replaced; choose an empty or new folder. Paths equal to, inside, or above Commonplace (`~/Documents/Commonplace`, `store/`, `files/`) or the open project folder are refused.

If WrOS cannot verify an older export, choose a new folder. The old export stays in place.

The export runs in the background so you can keep working, and `Esc` in Outline cancels it while leaving any earlier export untouched, up until WrOS starts finishing `LATEST.txt`. While the Markdown export box is open, view switches wait until you finish or cancel. Pasting, `Ctrl-Z` and `Ctrl-Y` work in the destination path box, while confirming a replace ignores undo and paste. If you're editing a source note in Outline (the *Edit PDF source note* box for a PDF, or *Edit Brain note* for an EPUB), finish or cancel it (`Enter` to save or `Esc` to cancel) before quitting or switching projects. While the export runs, paste goes to the active view, so keep your cursor out of any open editor or card draft. When it finishes, the status line reports how many files, canonical items, shared references and unfiled items were written. Each note is written once with a stable anchor, extra placements become links, Unfiled notes go to `unfiled.md`, and reader captures keep their source citations and quotes. If a top-level note contains a fenced code block, WrOS keeps the whole body and closes any unfinished fence so later links still work. When a field has validation warnings, the export shows those diagnostics beside the agreed field values.

## Exporting and restoring Commonplace

Use **File › Export Commonplace… › WrOS library bundle** (or `Ctrl-K`, then type *Export WrOS library*) to write a portable WrOS bundle of your notes, places, links, Library editions, PDF captures and Study review history. WrOS suggests `~/Documents/Copies/Commonplace-bundle-YYYY-MM-DD` (or `-2`, `-3` if that folder is taken) and refuses to overwrite an existing folder or write inside Commonplace.

If another folder takes the name you chose during export, WrOS leaves it alone. If WrOS says the bundle was published but its folder could not be synced, inspect the bundle at the path shown before trying again.

The export runs in the background so you can keep writing. When it finishes, the status line reports how many source files were included, any missing files by hash, and the history summary. Your encrypted backup in Settings remains the main recovery path.

To inspect or restore a bundle from a terminal into a new folder, run `grimoire wros outline inspect-bundle BUNDLE` or `grimoire wros outline restore-bundle BUNDLE NEW_DIR` (add `--require-blobs` to require every source file). See *On disk*.
