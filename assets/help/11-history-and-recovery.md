# History & recovery

WrOS never lets go of your words. There are several nets under them.

## Autosave

Every scene is saved two seconds after you stop typing, and never waits longer than twenty. Each save goes through a temporary file, so a crash can't tear a scene in half. Closing the terminal window, or the computer shutting down, saves first too.

## History

Restoring a backup into this project leaves current scenes alone. Look for
*From backup* and the date in scene history. Scenes found only in the backup
are marked *from backup* in Trash. Select one and press `u` to bring it back.
After reconnecting a restored copy, look for *From Drive* in history too.

On WrOS, every project keeps a timeline of small saves, writing sessions and changes from Drive. Scene history shows the scene's timeline versions newest first, with labels and dividers for marked sessions. For a project that syncs, importing it from Drive brings its timeline back. See *Writing sessions* for where the timeline is kept, what's in it and what goes to Drive.

- `H` in the outline (or *Scene history* in `Ctrl-K`) shows the scene's history. `↑` `↓` choose a version and the pane shows what's different from now.
- `PgUp` `PgDn` or `Space` scroll the differences.
- `Enter` restores that full scene, including its front matter details such as synopsis and compile settings. When those details differ from now, the preview warns you before you restore. Restoring is itself undoable, and today's words go into the history first.

Older plain Markdown copies in `.grimoire/history/` appear below the timeline. A long history opens with the newest hundred copies or so, and a `+` after the count means there are more. Go down to the last one and WrOS reads the next lot. A copy from before the first change in a sitting is still kept there, and if the timeline is unavailable you can use the saved copies. Outside WrOS, scene history still keeps dated copies as you work, before the first change of a session and before a restore or a replace across the project.

If a dated copy can't be put in its place, WrOS tells you where it kept the words.

When another program takes words out of a scene, WrOS keeps them in the history and shows you the new version. If the disk is full, WrOS can't do that. It tells you, goes on showing the words you had, and saves nothing over the file. Once there's room again it keeps them and shows the new version.

## Forget history

Maybe a deleted sentence is nobody's business, not even in the past of your project. *Project › This project › Forget history…* clears what the project said before. What it says now stays, word for word. The project's history begins again from there. Backups and sync wait until this finishes. Undo cannot bring the old words back, even if WrOS has trouble reopening the project.

The box lists what goes and what stays. On a small screen `↑` and `↓` show the rest of it. Type the name of the project's folder, as the box shows it, and press `Enter`. It can't be undone.

- **Goes on this laptop:** the timeline and writing sessions, the past in the book file, dated copies, and old files WrOS put aside. The Trash, milestones and scene variants go too. Press `Tab` to keep those three.
- **Editing notes, character knowledge and pins** stay, with what you say in them now. Older versions of them go. If a note is about a passage that isn't in the project any more, it says *(forgotten passage)*. A pin on such a passage shows the whole file instead.
- **On Google Drive**, WrOS asks Drive to remove the project's folder in `WrOS-History` and complete copies from before. Keep project sync on until Drive confirms. WrOS clears the complete copies it can still match to this folder, even if you stopped making them. If this laptop lost its list of copies, WrOS waits while an older copy could still belong to this project. Check Drive for separate copies, including after moving the project. WrOS retries while the project is open.
- **If project sync is off**, WrOS waits. Turn sync back on for that project and keep it on until Drive confirms. Check Drive for separate copies.
- **Stays:** encrypted backups, copies and exports you made, the old folder from before the new format, and whatever is on other computers. Google Drive keeps deleted files in its bin for 30 days. Earlier versions can stay longer, including versions marked Keep forever. You can clear both on Drive's website.

If words wait for a decision, like recovered ones or a sync conflict, settle those first. If a folder that has to be cleared, like `typst/`, is only a link to somewhere else, WrOS leaves what's behind the link alone. Put the folder itself back before trying again. If the power goes halfway, WrOS finishes the next time you open the project. It does the same when something can't be cleared, like a folder it isn't allowed to look in: the rest goes, and WrOS names what's left. A project in the old format has to move first: see *Your projects*. Commonplace has no *Forget history*, and its notes keep their past.
Type the folder name as it appears, including a question mark if it has one. F1 opens help while you type.

## Recovery

If WrOS can't copy the permissions on a scene, it stops the save so another writer's changes are safe. If a save fails or WrOS catches an application crash, it tries to keep unsaved words in `.grimoire/recovery/`. A power cut can lose changes that have not reached disk. Next time the project opens, WrOS offers any recovery copies back:

- **Restore them**: the saved versions go into each scene's history first. If one scene has several recovered copies, the newest comes back and the older ones go into its history. If the history can't be written, the scene stays as it is and the words wait.
- **Keep the saved versions**: the recovered words go to the Trash, not away. Take them out of the Trash and WrOS asks again.
- **Decide later**: WrOS sets the words aside and asks again next time. You can keep writing in that scene. Saving it leaves the recovered words alone. They follow the scene if you move, rename or delete it, and come back with it if you restore it from the Trash. If the scene's name has changed since, WrOS shows both names.

If another WrOS window closed badly while you kept writing in the same scene, its words are set aside too. WrOS offers them the next time you open the project.

If the scene some of those words belonged to has gone since (deleted, or renamed on another computer), they're still offered. Restoring keeps them in the Trash as a file marked *recovered*, to read, copy from, or bring back with `u`.

A note you were still writing can come back this way too, under the name *Note*: one on a PDF or an EPUB, a comment in Revision notes, or the text for a card with two versions. WrOS keeps its words if the window closes or the writing app restarts before you've saved it.

A note you leave open when the laptop locks or sleeps stays open, and WrOS keeps a copy of its words on the laptop. If the battery runs flat meanwhile, WrOS offers them under *Note* the next time you open the project. Each lock replaces the copy from the one before. Save the note or close it, and its copy goes too.

If WrOS reloads the outline and can no longer read a scene's file, it keeps any unsaved words for recovery and leaves the unreadable file alone.

Choose with `↑` `↓` and press `Enter`; no other key decides, so a stray keystroke at launch can't lose anything.

If `.grimoire/recovery/` or a folder inside it is unavailable or replaced by a link, WrOS leaves it alone and tries to keep a recovery copy elsewhere on this laptop. If that fails too, WrOS tells you to copy your words somewhere safe. If a project needs a new ID, WrOS keeps its recovery copies linked before it changes the ID. If it can't update a known recovery record, it leaves the ID alone.

If the power goes in the middle of a save, WrOS looks for what was left behind when you next open the project. It goes into that scene's history. If the scene is gone or WrOS can't tell which one it was, the words go into the Trash.

## When the project's folder goes away

A USB stick pulled out, a network drive that drops, a folder moved while its project is open: the project stays on your screen, and you can keep writing. The bottom row says the folder isn't there. WrOS tries to keep a copy on this laptop and tells you to copy your words somewhere safe if it can't. It checks which project has come back before saving.

If a later try works, WrOS tells you your words are safe on this computer. When the folder comes back, check the bottom row. If someone changed the scene, WrOS tells you where it put your version.

Once WrOS has kept a copy, you can close the project or shut down before it's back. WrOS offers the words when you open the project again, even if the stick has another name by then. If the project has no ID, a short opening shared by two projects isn't enough to tell them apart. If WrOS knows the project but can't tell which scene the words came from, it offers them separately. If the project IDs differ, the words stay on this computer even when a scene matches. Writing totals and sprints from while it was away aren't counted if you close first.

If another project opens at the same place while words are still being kept, those words stay with the project they came from.

When the scene saves, WrOS clears the copies this window made from the same saved version.

## The Trash

Deleting moves things to the **Trash** section at the bottom of the outline, and `Ctrl-Z` brings them back to where they were. Only deleting something that is already in the Trash removes it for good, and WrOS asks first. If the item changes while it's asking, say because a backup is being restored, WrOS keeps it and says so. Look at it again, then delete it if you still want to.
