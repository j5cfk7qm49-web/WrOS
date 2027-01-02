# Writing sessions

Writing sessions mark your sittings like a diary: *Tuesday evening · Act Two · 1,240 words*, so you can see what changed each time you sat down.

## On WrOS

Every project keeps a timeline of small saves, writing sessions and changes that come in from Drive. It's on from the first time you open the project. `H` in the outline shows the selected scene's versions. *Save this session now* marks a sitting whenever you like.

## Looking back

*Writing sessions* lists every session, newest first. The list of changes shows the titles your scenes and notes had at the end of the session. For one you removed, it shows the title from before the session. If a version cannot be read, you stay in the list.

- `Enter` or `→` shows the scenes and notes you worked on in that session, with the words you added or cut in each.
- `Enter` on one of them shows its text: what you cut is struck through, what you wrote is underlined. `↑` `↓`, `PgUp` and `PgDn` read on, `Home` and `End` go to its first and last line.
- `←` or `Esc` goes back a step.
- `s`, in the list, keeps the session you're in now.

The mouse does all of it too: click a row to pick it, and again to open it.

## Bringing a scene back

Open a session, open a scene in it, and look at what changed.

- `Enter` brings the scene back the way it was at the end of that session. If you deleted it during the session, `Enter` brings back the version from before the session.
- `b` brings it back the way it was before the session. If you created or deleted the scene during the session, `b` does nothing.

Both replace the scene details too. The words you have now aren't lost. They go into the scene's history first, and `Ctrl-Z` takes the whole thing back.

If writing or moving a scene was interrupted, WrOS tries to finish the copy when you open the project again. Check the scene's history if it still needs to be brought back.

If you've renamed or moved the scene since then, WrOS still finds it. If you moved it and rewrote most of it in the same session, WrOS may not. Then the earlier version comes back in its old place, and the moved scene stays as it is. A deleted scene or note comes back in its old folder or the nearest folder that still exists above it. If the whole notebook section is gone, WrOS makes it again for the note.

## Where it's kept

WrOS keeps the timeline on **this laptop**, in `~/.local/share/grimoire/sessions/`. Copying a project folder gives the copy its own independent history instead of writing into the original's, while moving a project keeps its timeline. When a project syncs with Google Drive, WrOS also sends Git bundles to `WrOS-History/<project>/timeline/`. Importing the project from Drive or rebuilding from bundles brings those versions and their saved session labels back in scene history. Any Git client can read the timeline. To open a full bundle, use `git clone "<file>.bundle"`. Later bundles may need the earlier ones.

The timeline holds your scenes, notes and settings. It leaves out exports and the project file in `.grimoire/book`. In projects with `.grimoire/book`, WrOS leaves the whole `typst/` folder out of the timeline, including files you put there yourself. Versions from before the project had `.grimoire/book` still have those files, and can go to Drive with them. Later ones don't. In other projects, a `typst/` folder is part of the timeline.

Your journal, productivity figures and review notes go to Drive with the timeline, in plaintext like your project. Normal sync no longer makes dated copies in `WrOS-History/<project>/<date>/`. If a timeline check or save cannot finish in time, WrOS leaves your local history untouched, keeps plain scene copies, and retries later. If a timeline save fails before sync, WrOS still keeps a dated copy of a local file it replaces or removes. Encrypted backups and restore are available in Settings › Backups and accounts › Backups.

## Outside WrOS

Writing sessions work as before and need Git installed. *Writing sessions* in `Ctrl-K` offers to turn them on for this project (`Enter`). WrOS saves your words before turning sessions on. If saving fails, try again after fixing the save problem. Each session is kept when you quit or use *Save this session now*. History stays on this computer, outside the project's folder, in Grimoire's data folder (`~/.local/share/grimoire` on Linux, `~/Library/Application Support/grimoire` on a Mac, `%APPDATA%\grimoire` on Windows). Grimoire never pushes it automatically.

## Older projects

On WrOS, existing writing history becomes the start of the timeline. Outside WrOS, a project from an earlier version may still keep its history in a `.git` folder inside the project. *File* offers **Move writing history out…** (in `Ctrl-K`, *Move writing history out of the synced folder*), which copies it to the data folder, checks the copy, and moves the old one to the Trash. Your scenes are never touched.
