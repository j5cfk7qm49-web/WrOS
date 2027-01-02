# Spelling

Misspellings are underlined as you write, from a built-in English dictionary. Names from your notebook are never flagged, and words inside `%% notes %%` are left alone.

## Fixing a word

- **Click** an underlined word, or **right-click** it. Its suggestions appear right under it, in the word's own capitals ("Teh" offers "The").
- Click a suggestion, or press its number, or move with `↑` `↓` and press `Enter`.
- Anything else you type goes on to the prose as usual, so clicking a word to fix it by hand never gets in the way.
- `F8` (*Spelling suggestions for this word* in `Ctrl-K`) does the same from the keyboard: suggestions for the word at the cursor, or for the next misspelling after it. `F8` again moves on to the next one.

A fix is a single step to undo with `Ctrl-Z`.

## Ignoring a word

Under the suggestions are three ways to stop a word being called a mistake:

- **Ignore for now**: until you close WrOS.
- **Always ignore — this project**: added to `dictionary.txt` in the project's folder, so it travels with the project.
- **Always ignore — every project**: added to your own list in `~/.config/grimoire/dictionary.txt`.

Taught it a word by mistake? *Settings › Writing › Editor › Words spellcheck was taught…* lists every one, this project's and your own. `d` on a word takes it back, and it's checked again. You can add or remove words while the dictionary loads.

The underline disappears everywhere the word appears, straight away.

Spellcheck can be turned off and on in *Settings › Writing › Editor*.

## Which English

WrOS knows **American, British, Canadian and Australian English**. *Settings › Writing › Editor › Spelling* steps through them (or `Ctrl-K` › *Spelling*), and it's remembered. British spelling uses *-ise* (*realise*, *colour*); all four accept *grey* and the other words novelists reach for.
