# Saving, history, backup, synchronization and mobile

## Five distinct guarantees

1. **Local saving:** existing atomic guarded manuscript saves; works offline.
2. **History and recovery.** WrOS keeps a local Git timeline for every project and sends it to Drive for projects that sync. Dated scene copies and crash/failed-save rescue remain available locally.
3. **Off-device backup:** versioned, verified copies with a tested restore. Existing optional Git remote push is not a new Google Drive backup service.
4. **Bidirectional sync:** compare versions, detect conflicts and preserve both sides. A simple upload/copy command is not this protocol.
5. **Google Docs interoperability:** a separate import/export/round-trip question, not implied by storing Markdown files in Drive.

Current cloud-related code detects known synced folders and preserves external edits/conflict copies. `grimoire-app` has stamp-checked mobile save APIs and the Android Tauri prototype uses them. WrOS also keeps readable Markdown copies of a project in Google Drive in step with the computer (below). There is no iPhone client or safe Docs round trip in WrOS.

Pin metadata is now project-local alongside layout state. Include it in a consistent project backup, but it never substitutes for the source Markdown files. Guarded pin-state conflicts are reported and require explicit metadata reload/relink; cards do not create a second source text to synchronize. See [PINS](PINS.md).

Journal facts are bounded daily metadata; reflections remain ordinary source Markdown in Notes. Include both in consistent project backups. Facts are sampled model observations, not an edit ledger, immutable OS audit log or backup; pending observations are memory-only until retry and can be lost on crash/explicit forced exit. Guarded conflicts never replace existing facts. See [JOURNAL](JOURNAL.md).

## Native encrypted backup (M9)

Native local/Google Drive encrypted snapshots and restore-to-new-folder controls
are now implemented through maintained Restic/rclone. See the complete
[native backup and recovery workflow](NATIVE_BACKUP.md) for setup, private recovery
keys, masked Google authorization, source/manifest checks, limits and failure
handling. Automatic backups and the durable offline retry queue are implemented.
Live Google acceptance and Google Docs round trips remain separate.

Prefer maintained rclone for explicit terminal OAuth enrollment rather than hardcoded client secrets. Verify the provider's supported current authorization flow; a browser on a trusted second device may be needed. Never ask users to paste access tokens into a manuscript or publish credentials. Keep rclone/account configuration private (0600), outside a synced project, with an optional secret store and revocation instructions.

Opt-in backup jobs stage a consistent saved revision, create versioned content, record a cryptographic SHA-256 manifest, upload only after explicit enrollment, verify the remote result and support a restore to a **new directory**. An interrupted job is resumable/idempotent and never relabeled verified until the hash/restore checks pass. Restic encrypts backups before upload. WrOS keeps the recovery key privately and can export a separate copy; losing every copy prevents recovery. Low-power/offline states keep the queue without blocking input.

Use rclone `copy`/versioned immutable destinations for initial backup evaluation, not a blind `sync --delete` of the only good copy. Bidirectional synchronization needs a base-version ledger, tombstone/conflict policy and safe application through existing guarded saves; never overwrite a dirty editor because a cloud watcher noticed a file.

## Readable Google Drive sync

**Add an EPUB…** copies one book from the linked account's `WrOS` folder into
Commonplace. Commonplace's encrypted backup still stores the edition and its
content-addressed file. The readable path under `Books/` is a second name for
the same bytes, recreated from the checked attachment when needed.
Your last place and EPUB bookmarks are local to Grimoire on this laptop.

Per project, opt-in: Settings › Backups and accounts › Backups › **Sync this project with Google Drive (readable files)**.
The project's Markdown files are copied, unencrypted, to `WrOS/<project>/` in the connected
Drive, and edits made there come back. The app syncs when the project opens, 90 seconds
after the last save or edit and every 5 minutes while it is open, never with unsaved
words. Switching projects saves first and syncs the previous project in the
background. A sync already in flight is followed by a final pass so it picks up
the save. Quit asks you to try again after the final sync. When the app receives
a window close, it can finish the sync in the background. Restart and Shut down
through the app proceed automatically after the final sync. Sleep lets sync run
alongside the lock. Offline attempts do not prevent leaving. A phone edit or a lost
laptop can miss the last couple of minutes of writing. Forced process termination
can interrupt the final sync.

- **What syncs.** Every ordinary file in the project, except hidden ones (`.grimoire/`
  with the book file is one), parked copies (`Scene (from Drive, 2026-12-31 10-00).md`, always
  with a date, so `Letter (from Dad).md` does sync), and the plain Typst copies WrOS makes in
  the top-level `typst/`. The file `typst/wros.typ`, here, on Drive or in the saved
  sync record, marks that folder as WrOS's. So does `book_file: true` in the project's
  Drive marker. Either one leaves the folder alone on both sides. Without either,
  the writer's own folder syncs. A `typst` folder deeper in the project still syncs.
- **Base versions.** A private ledger (`$XDG_DATA_HOME/grimoire/wros/sync/<project>/`)
  records the version both sides last agreed on, by MD5. A file changed on one side is
  copied to the other; the first sync of a project never deletes.
- **History.** Uploads update the existing Drive file so its revisions accumulate
  in Drive's version history (Manage versions on drive.google.com). WrOS normally
  stops making dated copies in `WrOS-History/<project>/<date>/`. If it cannot record
  the timeline before sync, it still makes a dated copy before replacing or deleting
  a local file. Drive's trash handles remote deletions. Before replacing or deleting a local
  export or a file in a synced top-level `typst/` folder, sync makes a dated copy
  even when the timeline is available.
- **Conflicts.** A file changed on both sides keeps the WrOS version in place and
  parks Drive's as `<name> (from Drive, <date> <time>).md` beside it; that file pauses
  until settled. With a shared version to compare, edits to different paragraphs
  merge by themselves once the open project is saved and up to date. If the edits
  clash, the writer picks their words, Drive's or both, clash by clash. If there
  is no shared version, the copy stays for review.
- **Delete guard.** A sync that would delete more than 5 files, or empty either side,
  stops and asks (**Sync and delete N files**).
- **Safe writes.** A local file is replaced only if it still matches what the sync read;
  an edit made meanwhile is left for the next run. Offline runs simply wait.

The project's identity is `.grimoire/sync.json` plus a `.wros-sync.json` marker in the Drive
folder, so a second computer can join the same folder later. Encrypted backups are
unchanged and remain the recovery path. In the marker, `"book_file": true` says that
the project has a book file, so an import makes a new one. Without it, the import opens as
a project from RC36 or earlier.

## Project timeline

On WrOS, every project keeps a Git timeline of small saves, marked writing sessions
and changes brought in from Drive. The local repository lives in
`~/.local/share/grimoire/sessions/<project-id>.git`. Scene history (`H` in the outline)
lists the scene's timeline versions and saved copies.

The timeline leaves out `.grimoire/book/`, exports, recovery copies and other local state.
When `.grimoire/book/` is present it also leaves out the top-level `typst/` folder.
In older projects without that directory it records the writer's own `typst/` folder. Restoring
a version writes only that scene, and the book file takes it in like any other save.
Rebuilding from bundles writes nothing into the project but its ID. A timeline that recorded these files before drops
them with the next change, and doesn't count them as words the writer deleted. Its
older entries still have them.

When sync is enabled, WrOS uploads append-only Git bundles to
`WrOS-History/<project>/timeline/<machine>/` at the end of a session, hourly during
long sessions and on reconnect. The bundles include the journal, productivity
figures and review notes in plaintext, like the project. Importing a synced project
from Drive rebuilds its local timeline. If Drive loses bundles, the laptop can
upload a full one. Any Git client can read the timeline. Use
`git clone "<file>.bundle"` for a full bundle and fetch incremental bundles in
order into a repository with the earlier history.

Outside WrOS, Writing sessions remains opt-in and local.

## Mobile and Google Docs evaluation

Plain Markdown in Drive can be backed up and opened with a compatible editor; edit one device at a time initially, finish saves, and verify the conflict workflow. Rich Google Docs conversion may alter YAML frontmatter, Markdown syntax, footnotes, scene structure or comments. Prefer exported DOCX review copies plus explicit import into an experimental/new scene until real tests show otherwise.

Required round-trip fixture: Unicode, YAML unknown fields/comments, scene metadata, inline Markdown, contextual footnotes, private annotations and chapter order. Compare body/metadata/reference identity, not just rendered appearance. If conversion loses information, document and enforce a safer one-way review or manual merge workflow; do not promise faithful Docs synchronization.

Word imports preserve footnote references and definitions in the scenes that use
them. Repeated references share one definition per scene, and multiple note
paragraphs retain their formatting. Imported labels use Word's numeric IDs under
the `docx-` prefix. A synthetic WrOS export saved again by LibreOffice retained
Unicode text and both paragraphs of its footnote through the app's import command.
The import creates a new project for review. The live iPhone and Google Docs check
remains in [issue 10](https://github.com/j5cfk7qm49-web/WrOS/issues/10).

## Status and credential gates

No Google account was enrolled or manuscript transmitted during implementation.
Live provider acceptance remains **Blocked** on account consent. Native encrypted
backups, automatic backup scheduling, the offline retry queue and readable Drive
sync are implemented. Google Docs interoperability remains separate.

Current tests: upstream mobile/sync conflict, atomic save, deleted/unavailable file behavior and recovery tests. Existing tests cover restore/hash verification, durable queue retry, interrupted-upload deduplication and sync conflict/deletion decisions. These test files do not establish a current passing run or live Google acceptance. Lesson 36 completes after a successful restore into a new folder. Lesson 37 completes after readable Drive sync reports synced; neither event establishes an iPhone or Google Docs round trip.

## M3b local two-buffer safety

Both open documents now share the existing guarded Project path. Tests cover a concurrently changed inactive document (external text adopted, local text parked), hidden-buffer autosave, failed-save replacement refusal, both crash-recovery drafts, canonical/hard-link/symlink ownership and external identity changes that pause saving/adoption without dropping either buffer. Clean external renames follow an unambiguous fingerprint; dirty missing files are parked before detachment. This is local safety, not an OS file lock, cross-process CAS, remote backup or successful restore from another device. See [WORKSPACES](WORKSPACES.md) for precise boundaries.
