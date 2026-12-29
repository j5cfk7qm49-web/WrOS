# The notebook & names

The notebook is the project's sections for things that aren't the story: **Characters**, **Places**, **Notes** and **Research**. Each note is a Markdown file, like a scene.

## Starting from a form

**Template Sheets**, near the bottom of the outline, holds blank forms: a Character Sketch and a Setting Sketch. Highlight one and press `f`: you name the new note, and it opens in Characters or Places as a copy of the form, ready to fill in. The sheet itself stays blank for next time. Change a sheet, or add your own, and `f` copies that.

## Names light up

The title of every note in the notebook is a **name**: as you write, names appear in the accent colour. A note can have other names too, with `aliases:` in its frontmatter:

`aliases: [Kae, the Ferryman]`

A link can use a name that ends in `.md`, like `[[README.md]]`. When that name fits two notes, the link needs the folder or a different name to tell them apart.

## Opening a name's note

Put the cursor on a name and press `Ctrl-O` (*Open the note for the name under the cursor*, in `Ctrl-K`). Its note opens **beside** the scene, with **Appears in**: every scene that mentions it.

- `Tab` moves into the note. `↑` `↓` choose a scene from *Appears in* and `Enter` goes there.
- `o` opens the note itself to edit it.
- `PgDn` or `Space` scrolls.
- `Esc` (or `Ctrl-O` again) puts the note away.

## Names that drift

*Tools › Revision › Check names…* (or *Check names for near-miss spellings* in `Ctrl-K`) finds spellings one or two letters away from a name in your notebook ("Kaelan" where the note says "Kaelen"), with where each one is.

Fixing a name keeps its possessive ending, as in “Kaelan’s coat”.

- `Enter` goes to the first place it's used.
- `f` fixes it everywhere in the manuscript at once. If something stops the fix, like a scene's history folder WrOS can't write to, nothing changes. The name stays on the list and the message says why, so you can try again.

Your notebook's names also teach the spellchecker, so they're never underlined.
