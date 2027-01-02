# RC37: history, Forget history, and a complete copy on Drive

**Draft: not yet approved by the owner.** It builds on [one file for the whole project](2026-12-24-rc37-book-storage-design.md).

## What a writer gets

- **A complete copy on Google Drive** of each project in the new format and of all of Brain: notes, outliner, cards, connections,
  highlights, source details, places in books, and media. It isn't encrypted, and the app says so.
- **Bring it back.** On an empty laptop: sign in to Google, choose *Bring back from Drive*, and the projects and Brain are there.
- **Drive says how it is.** One line on the Backups page: complete since when, or what is still missing and why. If the copy
  has been behind for a day, a notice says so.
- **History stays where it is** (`H` in the outline), with the same list and the same restore.
- **Forget history** clears the old words of a project everywhere WrOS can reach, and lists where it can't.

## Agreed with the owner

- A copy that really restores matters more than clever syncing. RC37 runs on one laptop.
- Not encrypted in RC37. Encryption or a better service may come later, so everything that talks to Drive sits behind one
  small boundary.
- The copy names its format. A format this version doesn't know is refused.
- Two devices are tested with simulated ones only. Nothing is built for two devices that are online together.
- A device stops counting only when the owner removes it.
- Tests use a stand-in for Drive, never an account.

## First: four faults to fix in the storage slice

Found by reading; each gets a test that fails first.

1. **A change from elsewhere, cut off halfway, is taken for ours.** Written, being tested: a note of what is about to be
   written, finished at the next opening.
2. **Taking in a changed plain copy can put small files back** to what they were when the project was opened: pins, dictionary,
   journal. The book must take in the whole folder first.
3. **A book saved by a newer WrOS is treated as damaged** when an older one lies beside it. It must be refused.
4. **Sources and citations aren't in the book file**, though the design says they are. Neither is a chapter without scenes.

## Three choices

### 1. How the copy travels

| | For | Against |
|---|---|---|
| **A. Whole files, one folder per device (chosen)** | Simple to check and to restore. A half-finished upload never replaces a good copy | Sends the whole book each time |
| B. Send only the changes | Small uploads | A chain of files, where one lost file breaks the copy. Must be tidied up, and Forget must rewrite it |
| C. The encrypted backup, for everything | Exists | Encrypted, needs its key, and can't be read by a second device |

A book file is expected to be a few MB. If measuring shows more than 20 MB after a simulated year of writing, B comes back.

### 2. What happens to today's project sync

Today each file of a project is synced with a readable folder on Drive, in both directions, so an edit made there comes back.

**It stays, for one device per project**, and stops carrying the top-level
`typst/` that WrOS makes (`typst/wros.typ` marks it). A writer's own `typst/` folder in an older project still syncs. That device writes the readable folder and takes in edits made on
Drive. Every other device leaves the folder alone and exchanges book files. Otherwise the same change would arrive twice, once as a file and
once in the book. If the owner removes that device, the next one takes over the folder.

### 3. Where history lives

**No fourth history.** Dated copies and the timeline stay the history a writer sees. The past inside the book file serves only to
compare devices. So there is no folder of saved versions: when a question is answered, the version not chosen goes into the
dated copies, where *Scene history* already shows it.

The complete copy includes the project file and dated scene copies.
Only project sync uploads the separate Git timeline as bundles. Importing the
readable project from Drive can rebuild the timeline from those bundles.

The timeline stops recording `.grimoire/book/` and WrOS's own `typst/`. They hold the same words again, and every save would make it grow.

## On Drive

```
WrOS/<project>/                    the readable folder, as today
WrOS-Copy/
  Read me.txt                      what this is, that it isn't encrypted, and how to bring it back
  projects/<project id>/
    <device id>/
      copy-<number>-<mark>.json    the list, written last: it makes an upload count
      book-<checksum>.wros         the whole book, made for this copy: what changes.wros holds is in it
    files/<checksum>               pictures, covers and anything else that isn't in the book file
  brain/<library id>/
    <device id>/
      copy-<number>-<mark>.json
      notes-<checksum>.snapshot    Brain's own checkpoint, and its pending part
      reading-<checksum>.json      places and bookmarks in books
    files/<checksum>               books, PDFs and audio
```

The list: format (1), number, kind, the project's or library's ID, title, device ID and name, time, WrOS version, the book number, and for each file its
name in the project, size and SHA-256. Files that weren't sent yet are named in it too. Its own name holds the start of its checksum, so a
damaged list is noticed, and a new one never replaces the one before.

- **Order of an upload:** new files under a temporary name, each checked on Drive and then renamed; the list last. Until then the copy
  before it counts. Each device keeps its newest list and the one before it. If the newest has files
  waiting, prefer the last complete list for the second place. Forget removes earlier lists even
  if they were complete. Until the next copy is up, Drive then has the project only as the readable folder,
  which has to sync for Drive to be cleared at all. Afterwards delete files no retained list needs.
- **Two laptops within seconds of each other:** one may clear away a picture that the other has just named, because Drive is slow to show the
  new list. The copy then says that the picture is missing, and that laptop's next copy sends it again, even if nothing else is new.
- **Files named by their checksum** are sent once, and never change.
- **WrOS's own small files** travel in packs: the dated copies of a day or a finished month in one file, and the rest together. A project has
  thousands of them, and Drive takes a second for each.
- **A device ID** is random, made on this laptop, and kept in the app's data folder, not in the project. A project that was restored or
  copied therefore never pretends to be another device.
- Pictures are on Drive twice, in the readable folder and here. The readable one can be changed by hand, so a restore can't rely on it.

## The boundary

```rust
/// Everything WrOS asks of a place that keeps copies.
trait Shelf {
    fn list(&self, folder: &str) -> Result<Vec<Entry>>;          // name, size, checksum
    fn put(&self, from: &Path, name: &str, mark: &Mark) -> Result<()>; // whole or not at all; mark: size and checksum
    fn get(&self, name: &str, size: u64, to: &Path) -> Result<()>; // checked by the caller
    fn delete(&self, name: &str) -> Result<()>;                  // for good, not to a bin
}
```

- `crates/grimoire-copy` holds the format, the upload order, the restore and the device list. It knows nothing about Drive.
- The Drive side is a small helper beside `wros-sync` that runs rclone with the sign-in that exists. It reuses the careful upload the timeline has.
- The stand-in for tests is a folder that can break off uploads, list late, double a name, be full, or give back changed bytes.
- Errors come as kinds: offline, full, signed out, limited, damaged. *Drive is full* must never read as *could not be reached*.
- Encryption later means one more `Shelf` around this one.

## When it runs

- **A project:** with today's sync, but at most every 10 minutes while writing, and when it is closed, switched or the laptop shuts down. First the
  book takes in the folder, then it is copied. Today that order is the other way round at closing.
- **Brain:** after two quiet minutes with changes, and when closing. Notes first, then media, in runs of limited length that carry on where
  they stopped.
- **Every project, not only the open one.** A project whose last copy is older than its last change is copied in the background.
- Never while the laptop runs on a low battery, and only over the network the sync uses today.
- Copying starts once the writer has read what goes to Drive and that it isn't encrypted, and has said yes. Nobody is switched over silently.

## Bringing it back

Offered in the welcome screen, *Import a project* and the Backups page.

1. List what is there, with titles, dates and sizes. Refuse unknown formats by name. Check for free space.
2. Download into a hidden folder and check every file, for Brain only the notes (step 5). A damaged or missing one is named; the
   device's earlier copy is offered instead.
3. A project: put the book file in place, let it write the folder, add the other files, open it and compare every word.
   Then move the folder into place in one step. The project keeps its ID, paragraph IDs and links; the device ID is new.
   Bringing back a complete copy does not restore the timeline, even if its bundles are on Drive.
   Project sync starts off.
4. Brain: restore into a new folder with Brain's own check. It goes into place only if there is no Brain, or an empty one. If there are notes already,
   both stay: the restored one lies beside it, and the screen says where.
5. Notes come first, so Brain is usable at once. Media follow in the background. Until then, a book says *still on Drive*, not *missing*.

A laptop with only the old Drive folder of a project imports it as today.

## Another device

For later, and tested with simulated devices.

- Before uploading, look at the other devices' lists. If a book is new, download it, and let the judge of the storage slice decide.
- **It fits:** the book takes it in and writes the working files. The editor loads them and clears its undo. The dated copies have the version before.
- **It asks:** the file waits in `.grimoire/book/waiting/`, the newest per device. A notice stays in the bar. The screen shows each chapter
  with *mine*, *theirs* or *both together*. The upload always carries this device's own book, never a half-answered merge.
- **Devices** on the Backups page lists each one with its last copy, and can remove it, after a question. A removed laptop that comes back keeps its
  words and is asked whether to join again. If too much has been trimmed since, its version becomes a project of its own.

## Forget history

In the project's menu (*This project*). It isn't offered while something is unsettled: unsaved words, recovery copies, open
questions, a running backup or sync.

The screen lists what will go, with counts, and what stays. The writer types the project's name to confirm.

| Cleared | Stays, and the screen says so |
|---|---|
| The past in the book file, and the file before it | Encrypted backups, on purpose: the last way back after a mistake |
| Dated copies, recovery copies, set-aside and damaged files | Copies and exports the writer made |
| The timeline here, and on Drive | The old folder from before the conversion |
| The Trash, milestones and scene variants | Other devices, until they have been online |
| Sync's own copies of the last agreed text | Anything other programs or people copied from Drive |
| On Drive: old copies, dated folders and the timeline | Drive's own bin, which keeps deleted files for 30 days. Earlier versions of readable files can stay longer, including versions marked Keep forever. |

- Milestones, variants and the Trash can be kept with one switch. The list says how many there are.
- **Order:** write down that a Forget is under way; make the new book without a past; check that it says exactly what the old one said; then clear.
  A power cut anywhere is finished at the next opening. Until Drive is reachable, the screen says *Drive still has old words*.
- The note that a Forget is under way turns into one that says whether Drive is clear. It stays in the project (`.grimoire/book/forgot.json`), so
  Drive is cleared whenever the project is open and Drive answers. Until then no timeline goes to Drive.
- A project with a `.git` folder of its own is refused, because that history may be the writer's.
- Afterwards the timeline begins anew.
- The book gets a new number. Only Forget raises it, never an edit, so it says which past a book has. A file with a lower number is
  old however much was written in it. Its device is asked about what it wrote since, and gives up the old past.
- Brain has no Forget in RC37. Its notes keep their past, and the help says so.

**Trimming** the book's past regularly isn't switched on in RC37. The rule is built and tested. Whether it is needed depends on the measured size.

## Not in RC37

Encryption, choosing media per device, two devices online together, conversion on a second laptop, a phone, and a Forget for Brain.

## How it is tested

- Each fault above, and each point where an upload, a restore or a Forget can stop: cut there, open again, compare every word.
- The stand-in for Drive with all its troubles, over random days of writing with one, two and three devices.
- **The rare word:** put one into a scene, a note, a picture's description and a milestone; delete it; Forget; then search every file, the
  timeline, unpacked, and the stand-in for Drive.
- A VM test: write, copy, wipe the disk, bring everything back, compare.
- Only the owner can check real Drive: a restore into an empty folder, a full Drive, and whether Google keeps earlier versions of deleted files.
- Measured on simulated books: the size of the book file after a year, and the time for a copy.

## Order of work

1. The four faults, and the timeline without the book. 2. The format, the boundary and the stand-in. 3. Copying a project, and closing in the
right order. 4. Bringing a project back. 5. Brain, there and back. 6. The Drive helper and the Backups page. 7. Forget history. 8. The other
device: waiting files, the question screen, the device list. Help and changelog go with each step.

Steps 1 to 6 make the copy whole. If time runs short, 8 can wait, because RC37 stays on one laptop.

## Questions for the owner

1. **Milestones, variants and the Trash:** may Forget history clear them unless you switch that off? *My pick: yes, because they hold full old text.*
2. **Encrypted backups:** should Forget leave them, and only say so? *My pick: yes. They are the last way back after a mistake.*
3. **Media:** may everything in the Library go to Drive, whatever its size? *My pick: yes, with the size shown before the first copy.*
4. **Pictures twice on Drive:** fine? *My pick: yes. It makes the copy independent of what is changed by hand.*
