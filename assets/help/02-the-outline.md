# The outline

The outline is the project's folders and files, shown as a tree. Every change you make here is a change on disk: renaming a scene renames its file.

## Moving around

- `↑` `↓` or `j` `k` move.
- `→` or `l` unfolds; on a scene it opens it. `←` or `h` folds, or jumps up to the folder above.
- `Enter` or `Space` folds and unfolds a folder, or opens a scene.

## Making things

In an essay or article, select the manuscript and press `n` for a section. In the notebook the same key makes a note.

- `n` a new **scene**: at the end of the chapter you're in, or in a notebook section, a new note there.
- `c` a new **chapter**, named for you ("Chapter Four"), at the end of the part you're in.
- `p` a new **part**, at the end of the manuscript. If your project calls its parts something else, like Acts, `part_label` in `project.toml` says so and WrOS uses that word everywhere.
- `N` a new **folder** beside the one selected.

Each asks for a name, with a suggestion already filled in. Type to replace it, or press `Enter` to take it. To mend the name instead, `←` `→` `Home` and `End` move through it and `Delete` works too, as in every box you type in. Nothing is ever renumbered to make room: a new item goes at the end.

Right-click a row in the manuscript outline in Write to select it and open the Project menu.

## Renaming and deleting

- `r` renames what's selected. The file is renamed to match, and keeps its number and place. A `[[link]]` that means this one alone goes with it, in real files inside the project, and the words you wrote stay on the page. Linked files and folders are skipped. If the new name matches another scene, the link can include the folder too. If a rename stops halfway, WrOS tells you which files it could not move back. If two notes share the name, the link stays as written and WrOS names the file to check.
- `d` deletes it. WrOS asks first, by name, and moves it to the **Trash** section at the bottom of the outline.
- Deleting something that is **already in the Trash** removes it for good. That one asks too.
- `d` on the **Trash** itself empties it: the items counted in the confirmation go for good.
- `u` on something in the Trash **restores** it under its old name (*Restore from the Trash* in *Project* and `Ctrl-K` too). It follows its old folder if you moved or renamed that folder. If its number is taken, WrOS makes room for both items. If its folder has gone since, it's made again when restoring the whole item. Unfold a deleted chapter and press `u` on a scene to restore just that scene. If its folder is gone, the scene returns to the top of its section. WrOS refuses to restore through linked folders or from a record pointing outside the project, leaving the item and its record in the Trash.

If a move finishes and the revision notes can't follow, WrOS says to reconnect them. The file is already at its new place.

## Details

`i` on a scene shows its **details** (*Project › Scene details…* while you're writing it, or `Ctrl-K` › *Scene details*):

- **How far along**: idea, outline, draft, revised or done. `←` `→` change it, and so does a click on the word.
- **Point of view**: whose eyes the scene is seen through.
- **What happens**: the scene in a line. The corkboard shows it on the card.
- **Word goal**: how long you mean it to be. The page's title shows how far you are.
- **When you export**: *left out* keeps the scene in the project and out of every export and compile.

On a page that goes before or after the story (a title page, a dedication), `i` asks one thing: whether it *goes in* when you export, or is *left out*.

On a note in the notebook, `i` sets its **other names**, with commas between (*Kae, the Wren*). The notebook lights those up in your prose too.

`↑` `↓` (or a click) move between them, and the line under the one you're on says what it's for. `Enter` saves, and `Esc` leaves everything as it was. It's all kept at the top of the scene's own file (`status`, `pov`, `synopsis`, `target`, `compile`), the same lines you could write by hand. WrOS won't change the details of a scene that's read-only or that it couldn't read.

## Moving things

WrOS never moves a chapter or a part over something that's already there. If another computer on a network drive takes the name first, yours stays where it is.

- `K` and `J`, or `Alt-↑` and `Alt-↓`, move the selected scene or folder up and down (*Move up* and *Move down* in `Ctrl-K`). At the ends of a chapter a scene crosses into the next one.
- If another window is rearranging the same project, let that move finish and try again.
- You can also **drag** a row with the mouse.
- On a section heading (Characters, Places…), the same keys change the order of the sections. WrOS leaves unrelated settings untouched and refuses to rewrite an unreadable or unusual `sections` layout.
- `[[links]]` in your notes follow a scene when it moves. So do its conflict copies, if it has any. If another file already has the name a copy would get, that copy keeps its old name. If a move would put two items at the same name, WrOS refuses it before changing anything on disk. If a manuscript folder can't be read, exports wait until it can so no chapter is silently left out. A linked folder is never opened, and a linked file that points outside your project is left out.
- Moving a scene between chapters skips empty parts. If a file gets in the way while a move is being undone, WrOS keeps both files and says where to find the one it was moving.

## Taking it back

`Ctrl-Z` in the outline undoes the last delete, rename, move, new item or change in a details box; `Ctrl-Y` redoes it. A deleted scene comes back out of the Trash to exactly where it was. A rename you take back leaves the file, its title and every link just as they were.

Scene, chapter and part titles keep what you type, including punctuation and emoji. WrOS tidies the file and folder names on disk. If you rename a chapter or part folder outside WrOS, the folder's new name becomes its title.

## Other keys here

- `H` the selected scene's **history**.
- `b` the **corkboard**.
- `v` shows the selected scene **beside** the one you're writing.
- `/` finds in the whole project.
- `t` or `F9` changes the theme.
