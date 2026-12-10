# WrOS, Neon round 70: tell console writers how to switch views without Super

Your round 69 finding: on the plain-text console session (`WROS_SESSION=console`, the fallback
when graphics don't start), Grimoire reads keys from the terminal. The Linux console never
delivers Super, so Super+1 to Super+4 do nothing there. The help presents them as working
everywhere: `24-every-key.md` (rows for `Super+1`, `Super+2`, and the line "Open read with Super+2
or Find anything"), `27-the-menu.md`, `28-wros.md` (around "or press Super+1 through Super+4"),
`26-your-projects.md`, `40-read-an-epub.md` and `41-side-by-side-views.md`.

New branch `neon/console-views-help` from `rc36/epub` (fetch it first). Only `assets/help/*.md`
changes, plus `CHANGELOG.md` if a writer-visible line is warranted. It isn't a behaviour change,
so probably not.

1. Confirm from the code which keyboard routes switch views on the console: the Ctrl-K palette
   entries "Write" and "read" (you found them in `src/palette.rs`), the Esc menu bar rows, and
   anything else. Don't add keys.
2. Add one short, plain sentence where a console writer would look first: `24-every-key.md`, next
   to the Super rows, and `28-wros.md`, where it describes the console session if it does. For
   example: "On the plain-text console, Super doesn't reach WrOS. Use Find anything (Ctrl-K) or
   the menu bar instead." Don't repeat it in every topic. Elsewhere, Super+N stays as written,
   since it's right on the graphical desk.
3. Follow `CLAUDE.md`'s help rules: casual, warm, plain, short sentences, no em dashes, menu
   paths with `›`.
4. Keep `24-every-key.md`'s tables valid: `every_key_in_every_key_does_something` presses every
   key in its tables. Put the note in prose, not in a table row, and don't put non-keys in code marks.

## Checks

`cargo test --locked -p grimoire-tui --bin grimoire ui_tests::every_` (the help tests),
`ui_tests::every_topic_fits_and_scrolls_at_80x24_and_120x35`, then `gates`.

## Return

`git format-patch` from the `rc36/epub` commit you branched from, and `WrOS-Neon-result-r70.zip`
with the patch, `NEON_REPORT.md` (what changed, which routes you confirmed in the code) and the
check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
