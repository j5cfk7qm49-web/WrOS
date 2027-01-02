# Sync & conflicts

## Encrypted backups and restore

Open Settings › Backups and accounts › Backups. It creates encrypted Restic
snapshots on a local backup drive or Google Drive. Export the recovery key to a
private separate device: losing it makes the backup unreadable.
Open Settings › Backups and accounts › Google Drive. Choose Link Google Drive
with your phone when offered. You can also run `rclone authorize drive` on a computer
you trust: paste its answer under **Connect Google Drive**, or bring it on a stick with
**Connect Google Drive from a file on a USB stick**. Local editing works offline. Configured
backups, Drive sync and update checks can use the network in the background.

To start, open **Where backups go** on the Backups page. **New backup on a local drive** asks for a new
folder on the drive, **New backup on Google Drive** for a folder there, such as `drive:WrOS backups`. If you see
**Link Google Drive first**, that row takes you to the page where you link it. Then open
**Recovery key** and choose **Export recovery key**. Give it a place on another device, such as a USB stick
you keep somewhere else.

**Create encrypted backup of this saved project** saves both buffers and refuses source conflicts. It
stages a consistent saved project, creates an encrypted snapshot, restores it,
and compares every file name, size and SHA-256 before reporting success.
**Create encrypted backup of Commonplace** does the same for your notes and library. Select
a snapshot for this project to keep your current writing and put different scene
versions in History and missing scenes in Trash. The project keeps its Drive link. WrOS goes by the
project's folder name, so if you have two projects with the same name, check
the backup is from this one.
To recover the full snapshot, including other files, choose a new folder.
The restored copy starts with sync off. When you reconnect it to Drive,
different Drive scenes go into History. Editing a restored scene lets it
sync again. If Drive sync wasn't on yet when the backup was made, the copy
doesn't know its Drive folder. WrOS then takes the project's name, or that name with
a number, like *Project (2)*: the first one that no WrOS project has used, even one
that no longer syncs. If Drive already has an ordinary folder with that name, WrOS
uses it and compares what's in it, so look there before you turn sync on. Scenes that
differ are kept side by side, like any other conflict. The copy isn't compared with
the project's old folder.
**Restore with your settings**, under a snapshot, brings back your WrOS settings as well. The ones you have now
go into a folder with the date first.
Commonplace always needs a separate folder: **Restore Commonplace** asks for a new one, where you can look at its notes before you bring any back.
Connect existing repository and recovery key works after losing the original
machine. A same-disk folder is not protection from losing that disk. Refresh
snapshots explicitly after reconnecting. If a backup was cut off and the next one says the repository is locked,
choose **Recover an interrupted repository lock** under **Recovery key**.
Choose **Older snapshots** or **Newer snapshots** to browse up to 50 project
and 50 Commonplace snapshots per page. Refresh returns to the newest page.
Cancel stops the operation and preserves the active manuscript. Delete clears a
setup field. Configured backups run after saved changes and ten minutes without
editing, at most hourly, with delayed retries after failures.

Is the backup drive not at hand? Under **Offline queue**, **Queue saved project for offline backup** notes
that this project needs one. **Run queued backups and retry interrupted jobs** makes it once the drive is back.
**Clear pending backup queue** forgets what's waiting.

To put readable copies of a project on Google Drive, open the project and choose **Sync this project with Google Drive** on the
Backups page. **These copies aren't encrypted.** Anyone who can open your Google account can read them. **Sync now** doesn't wait for the next time, and **Stop syncing this project** turns it off. The files
stay where they are, here and on Drive. If a sync would delete more than five files, it waits, and **Sync and delete … files** lets it go on.
If Drive stops answering, **Verify Google Drive connection** on the Google Drive page says whether the link still works.
**Relink Google Drive with your phone** or **Reauthorize Google Drive** makes a new one, and
**Reauthorize Google Drive from a file on a USB stick** does it with a file you made on another computer.
**Disconnect Google Drive and remove local credentials**, on the Google Drive page, forgets the link to your
account on this laptop. Your projects, recovery keys and snapshots stay. To end it at Google as well, remove WrOS in
your Google account's settings.

If you save a file while sync is waiting to start, WrOS can leave it for the next sync so your save goes into history first.

Readable Google
Drive sync runs on opening, 90 seconds after the last save or edit, and every five
minutes while the project is open. When you switch projects, the one you left gets a
final sync in the background. If it was already syncing when you left, the final
pass runs next to try to send your latest changes. In a project with a book file,
the book file takes those words in first. Quit asks you to try again
when sync finishes. If you close the window, or the terminal WrOS runs in, the
final sync runs in the background for up to ten minutes. If it cannot finish,
WrOS tries again when you next open the project. Restart and
Shut down carry on by themselves after sync.
Sleep locks straight away while sync runs. Offline attempts do not prevent leaving.
A phone or a lost laptop may miss the last couple of minutes of writing. Uploads
update the same Drive file, keeping its revision history. Google Docs round trips
remain unavailable.

If WrOS cannot check the whole project or identify its Drive folder, sync stops.
If a file changes before WrOS can copy or delete it, sync can skip that file.
Sync again to compare the versions.
Drive gets your scenes, notes and the project's other files, but none whose name starts with a dot,
or that are in a folder like that. Parked copies (*Scene (from WrOS, 2026-12-25).md*, say)
stay on this laptop until you settle them. An encrypted backup has them too. Sync leaves out the book file and the plain
copies in `typst/`, because WrOS makes them from those files. The complete copy below
has the book file, with its past. If the plain copies are on Drive already, sync leaves them as they are, and you can delete them
there. When you import a project from Drive, WrOS makes them again.
Sync skips the top-level `typst` folder if Drive marks the project as having a book file, or
if `typst/wros.typ` is here, on Drive or in the last sync record. Otherwise your own folder
syncs. Deleting it on Drive would take it away here too. A folder further down, like
`research/typst`, still syncs.
Sync keeps 256 MB free on this laptop. If the files on Drive would leave less than
that, it stops before copying any. Sending a file over 8 MB takes room for a copy of it.
If there isn't enough, sync tells you which file has to wait and sends the rest.
Drive can hold two files with the same name, or a name this laptop can't use, like
one that's too long. Sync skips those files, says how many, and carries on with the
rest. Rename them on Drive and sync again. If a scene with a very long name changed on
both sides, sync skips it too, because there's no room in the name to mark a copy. Give it
a shorter name here and sync again.

## A complete copy on Google Drive

If WrOS loses track of which copy belongs to a project, it starts a separate one. The earlier copies stay on Drive. A successful check clears the warning for an unchanged project.

Sync puts your scenes on Drive as files you can read. The complete copy includes each project
in the new format with its dated scene copies, and all of Commonplace with its books, PDFs and recordings.
Bringing back a complete copy does not restore the timeline. Only project sync sends the
timeline to Drive. To get it back, import the synced project from its readable folder on Drive.
Turn it on in *Settings › Backups and accounts › Backups*: choose *Keep a complete copy of
everything on Google Drive*. It starts only after you say yes there.

WrOS needs the laptop's saved ID to keep adding to its copies. If the ID file can't be read, WrOS stops and reports the problem.

**The complete copy isn't encrypted.** Anyone who can open your Google account can read it. For a
copy that only you can read, use the encrypted backups above. It also takes about as much room on Drive
as your files take here, and some more for the copy before it: when a file changes, its older version stays until that copy goes.
The page says how much your files take before you say yes. If it can't read some folders, it says *at least*.

- WrOS looks for changes every ten minutes, and sends only what is new. The project you have open
  goes first, then Commonplace, then your other projects.
- It finds the projects in your Documents folder, up to three folders deep, the last few you opened
  and every one it has copied before. It stops looking after 500 projects or 5,000 folders. If you
  keep a project deeper, somewhere else, inside another project or in a folder whose name starts
  with a dot, or have that many, open it once and it's copied from then on.
- When you quit or shut down, WrOS tries for about three minutes to send your last changes.
  If a copy is already under way, it has to stop first, and that can add a little.
  Anything left waits for the next run.
- It waits while the battery is at 20% or less.
- The first copy also waits if sync is running.
- The Backups page says when the last copy was made. If files can't be copied, the page marks the
  copy as incomplete. It counts the missing files and names up to five of them. If a copy has been
  behind for a day, WrOS tells you.
  If a check fails, the page shows the problem until WrOS can check again.
  A copy can include the last saved project text even if a later check could not read a file.
- The list includes reading places too large to copy. A reading place can be up to 1 MB.
- *Copy everything now* looks right away. It also tries the files that couldn’t be copied again. Otherwise WrOS tries those once an hour. While it runs, that line shows the copy is running.
  *Stop keeping a complete copy* stops uploads of complete copies in every window. What is on
  Drive stays there.
- If a project's last changes weren't copied and its folder is gone, like one on a stick you took out,
  the Backups page says so for 30 days. Put the stick back and they're copied. A project you moved is
  copied from its new place. An older copy of the project doesn't count as the one you moved. The
  page keeps saying what's missing. This includes review comments, exports and Typst files.
- A project copied by hand gets its own copies on Drive even if the original is on an
  unplugged stick.
- A project in the old format isn't copied. Move it first: see *Your projects*.

The copy is in the folder `WrOS-Copy` on Drive. Leave its files as they are: WrOS checks each one,
and a changed one can't be used. If several files have the same name and one might still be good,
WrOS leaves them alone and reports the problem.

**To bring something back,** open Backups › *Bring back from Google Drive* and choose *See which
copies are on Google Drive*. On a new laptop you can also get there with *File › Open another
project… › Import a project… › A complete copy on Google Drive*. Each one says its date, its size and the laptop it's from. There can be
two of each project, or three. WrOS keeps the newest copy and the one before. If something was missing in that one, it keeps the last complete one too.
Keep project sync on until Drive confirms that Forget history has cleared earlier copies. With sync off, old copies can stay on Drive. If the newest copy is
damaged, try another one.
If several files have the same name, WrOS looks for one that matches the copy. To unpack your notes, you need 512 MiB free plus twice the size of your notes.
WrOS can keep using a verified file on Drive even if another file has the same name. If a file changes while WrOS is packing it, it may wait for the next copy.
The latest copy from the same laptop comes first even if its clock went back or you renamed the project.
If an upload disappears before it finishes or its file list is too big to bring back,
WrOS reports the problem and keeps the previous copy.

- You can cancel before WrOS puts the project or notes in place.
- After an interruption, WrOS clears only temporary folders it marked for the restore.
- A project comes into a new folder in Documents. Nothing on this laptop is written over. WrOS
  compares every word before the folder appears. Sync is off in it until you turn it on.
- Commonplace comes back with its notes first, even if there is no room for all its books,
  PDFs and recordings. Those follow in the background as space allows, and WrOS says how much
  the next one needs if it has to wait. Your reading places
  stay as they are. WrOS adds only missing places. If some reading places can't be saved,
  WrOS tells you and brings back the others. After an interruption, it tries the
  reading places it could still find. If Commonplace was empty, open views refresh
  when the notes come back.
- WrOS won't download a file through a symbolic link. It can save downloads on
  drives that support saving to a new name without replacing a file, including
  USB sticks without hard links.
- When you try again after an interruption, WrOS clears its unfinished download
  before checking how much room is free.
- WrOS saves the download list before putting your notes in place. If that fails,
  check the folder and try again. Downloads go on after a restart. If WrOS cannot
  read a list, it tells you. Reopen WrOS once the folder is available. If your Documents are
  on a drive that is out, the downloads wait for it. If another library takes the
  place of yours in the same folder, WrOS tells you and stops those downloads.
- A file damaged on Drive can still be missing when the other downloads finish.
- WrOS checks a file that's here before it counts it as back. If the files differ,
  move the one here aside so the download can finish.
- If Commonplace has notes already, they stay. The one from Drive goes beside it in Documents.
  To use that one instead, wait for the downloads to finish and quit WrOS. Give the old
  *Commonplace* folder another name, and rename the folder WrOS reports to *Commonplace*.
- If WrOS says the folder for the downloads changed, bring the copy back again to get the rest.
- If a file is damaged on Drive, WrOS names it and brings back the rest.

If you save at the very moment sync brings in a file, or sync is cut off partway, WrOS
can find words it can't safely put back. It keeps them beside the scene as
*Scene (from WrOS, date)*, or *Recovered from an interrupted sync date* if it
can't tell which scene they're from or that scene's name is very long. Read that copy before you delete it.

WrOS checks for a replacement even when a scene keeps the same size and date.
It checks pictures and the list of sources this way too.

If another program saves a scene in the same instant as WrOS or sync, you can find an
extra copy beside it. It can hold your own words, that program's, or the version from
Drive. Its name says *from Drive*, *from WrOS* or *from* this computer's name, and the
date. WrOS keeps it in case that program is still writing to it. Once that program is
done and you've read the copy, you can delete it.

Each sync record for the project (the file
list and the list of unresolved copies) must fit within 2 MiB. If either is
too large, keep both copies and make an encrypted backup before reorganizing.
If an older WrOS already made one larger than that, sync carries on as long as it
doesn't grow. Settling copies and deleting files you don't need makes it smaller.
Sync can't read a record over 64 MiB, and stops.
The backup guide also explains how to find earlier versions on Drive and what happens
when both copies change or sync asks to delete files. You can read it on this computer:
/run/current-system/sw/share/doc/wros/docs/NATIVE_BACKUP.md

A queued backup that passes its restore check on retry is kept as the latest
verified copy. In Library, **Review drops…** returns to the first page if the
Drive inbox changes between pages. WrOS needs a Drive checksum to check each
file. If one is missing, wait for the upload to finish and refresh.

## Projects on Google Drive

Open Settings › Backups and accounts › Google Drive › Your Drive files.
It lists your whole Drive, folders first. Items with a copy on this laptop say so. A file or a
whole folder (**Copy this whole folder to this laptop**) copies to a new place here, and the copy is checked against Drive
before it is kept. When the folder you are in is a project, the first row is
*Import this project…*. The copy goes beside the project you have
open, and opens once the check passes. You write on that copy; the project on
Drive stays as it was. A project you've copied has a row under it, **Open the copy of** and its name.
**Go to a Drive folder by name** takes you straight to one, such as `drive:Novels/Drafts`.

A project is a folder, so any sync service carries it: Dropbox, Google Drive, pCloud, Box, OneDrive, iCloud Drive. WrOS checks for outside changes and keeps conflicting versions for review. Keep a separate verified backup too.

## Two devices change one scene

**Nothing is ever written over.** Before every save WrOS checks the file on disk. If it changed somewhere else, the other version stays the scene, and your words from here are kept beside it as a *parked copy*.

Sync services make their own copies when two devices clash: Dropbox's "conflicted copy", pCloud's "(conflicted)", Box's "(1)", and so on. WrOS also recognises a Box copy with an email address in parentheses if the original sits beside it, even if all the words changed. They appear right under their scene, marked with where they came from ("Dropbox copy"), and they're never counted or exported twice. They move with their scene. A copy of *Project Format* stands right under it in the same way. If you rename a scene and another file already has the name its copy would get, the copy keeps its old name, and the bottom row names it.

A name alone isn't enough: *Letter 2* beside *Letter* may be the second letter. There WrOS compares the words, and a scene with words of its own stays a scene.

While there are any, the status bar says `⚠ 1 conflict`.

## Settling a conflict

WrOS merges Drive edits in different paragraphs automatically when it has a shared version to compare. It waits while the open project has unsaved edits. If the changes clash or there's no shared version, the Drive copy stays beside the scene for review.

If a missing scene comes back while you compare a copy, WrOS keeps both. Compare them again before choosing.

*Settle conflicts…* (menu or `Ctrl-K`) lists every copy. Choose one and it opens beside its scene, with how much longer or shorter it is. Then:

- `1` **take the copy**: the scene's own words go into its history first;
- `2` **keep the scene**: the copy goes to the Trash;
- `3` **keep both**: the copy becomes a scene of its own, right after the original. A project has only one *Project Format*, so there you keep one of the two.

With a shared version to compare, a copy from Google Drive also offers `4` **merge paragraph by paragraph**. A paragraph or spacing change made on only one side is kept as it is, including stanza breaks and blank lines inside fenced blocks. Where both sides changed the same paragraph, you see both versions with the words that differ marked. When both sides changed the same blank-line separator, the Merge box shows whitespace labels (such as line breaks, spaces or tabs) instead of marked words, and the same `1`, `2` and `3` keys apply. Press `1` for yours, `2` for Drive's or `3` for both. `Tab` picks which version the arrow keys scroll; the mouse wheel scrolls the one under the pointer.
If your last choice couldn't be saved, try it again once you can save. Your earlier choices are still there. If the scene or the copy changed while you chose, the box closes and you compare them again.

Merging writes the result straight to the scene and moves the untouched Drive copy to the Trash. If either file changed on disk or saving fails, both files stay as they were. If moving the Drive copy to Trash fails, WrOS tries to restore the scene to its earlier text without overwriting a newer outside edit, and keeps the merged text in a copy beside the scene. It then leaves that merge alone until the scene or the Drive copy changes, or you settle it in Conflicts, so copies don't pile up. If rollback cannot run, the scene may keep the merge. If another change arrives at the same moment, WrOS keeps that edit beside the scene and tells you where to find it. Always check the reported message instead of assuming both files stayed unchanged.

One `Ctrl-Z` takes it back. Nothing is ever deleted.

## Files that aren't here yet

A file your sync service hasn't downloaded (online-only, still arriving, or offline) is shown in the outline as *offline* and is never saved over. WrOS reads it once it arrives. Export waits until every scene can be read.

## Files that blink

Some services replace a file by removing it for a moment. A scene that vanishes briefly isn't treated as deleted, and a file still being written isn't read until it settles.

## Names

Everything WrOS names is safe on every service and computer: no characters Windows forbids, nothing too long, and never two names that differ only by capitals or accents (on a Mac, on Windows and in Box, `Wren.md` and `wren.md` are the same file). If two such files are already in a folder, both are shown marked *name clash* for you to rename.

## Good habits

- Keep the project's folder available offline ("Always keep on this device", "Make available offline").
- Don't put one project in two sync services at once.
- Let the service finish syncing before you open the project on another device.

At launch the status bar says which service the project is in.
