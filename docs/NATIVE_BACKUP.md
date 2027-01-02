# Native encrypted backup and restore

Open **Settings › Backups and accounts › Backups › Where backups go**, or open
Backups from the dashboard backup widget, then choose **Where backups go**.
Choose **New backup on a local drive** and enter a new absolute repository folder,
or link Google Drive and choose **New backup on Google Drive**. A folder on the
same filesystem does not protect against losing that disk.

Restic creates an encrypted repository and WrOS generates a private random
recovery key. **Export recovery key** writes a new file without replacing any
existing file. Keep that copy private and separate from the repository, ideally
on another safe device. Without the recovery key, the encrypted backup cannot
be restored. Keys and optional Google credentials are stored under
`$XDG_DATA_HOME/grimoire/wros/backup` (default `~/.local/share/grimoire/wros/backup`),
with private directory/file permissions; they never go in a manuscript.

**Create encrypted backup** first saves both manuscript buffers and refuses
unresolved source conflicts. A worker stages the entire project folder, including
notes, project-local metadata, history and empty folders. It checks that the saved
source stayed unchanged, creates an encrypted Restic snapshot, restores that
snapshot to a temporary folder, and compares all names, sizes and SHA-256 hashes
before recording **Restore checked**. These dates describe an actual prior restore
check, not a claim that a disconnected device or remote repository is presently
healthy. Local backups run without network access.

Automatic backups can use a shorter check while the project's last complete restore
check is under a week old:

- compares the snapshot's list of files, folders and sizes with the project;
- reads back the snapshot's manifest, which must list every file's SHA-256;
- reads back only the files changed since the last checked snapshot, and
  compares their SHA-256 hashes.

Unchanged files are the same encrypted pieces the last complete restore read
back. A complete restore runs again once a week has passed, when more than 200
files changed, or when the shorter check cannot finish. **Back up now** always
restores completely. Any difference stops the backup from being recorded as
checked.

Select a snapshot to restore into a **new folder**. The original and all existing
destinations remain untouched. The destination is published only after Restic's
verification and the complete manifest comparison pass. A failed restore remains
under an explicit `.wros-restore-incomplete-*` name for review. Nothing opens the
restored folder automatically. To recover after losing a machine, install Restic
and WrOS, choose **Connect existing repository and recovery key**, select the
repository and your separately retained recovery file, refresh snapshots, and
restore into a new folder. This works without the original project or WrOS state.

While an operation runs, the row under **Cancel current backup operation** shows
its step (checking, copying, encrypting and saving, restoring, comparing), the
percentage Restic reports for the long steps, and the time taken. When nothing
runs, that row shows the newest listed snapshot and any queued backups. The
helper runs in a session of its own with no terminal, so Restic can never hand
the writing console to the rclone it starts for Drive.

Cancel stops the operation's process group. After a crash, use **Recover an
interrupted repository lock** to remove only Restic's stale locks, refresh
snapshots, and retry. A completed snapshot whose verification was interrupted
stays visible without a restore-checked receipt; an explicit successful restore
can qualify it. Automatic backups prune older automatic snapshots. They retain
all from the last seven days, the newest per day through 90 days, then the newest
per ISO week. Manual snapshots and each project's latest verified snapshot are
retained. Offline/missing
destinations report failure and record the saved project in the private offline
backup queue (`queue.json`) for retry (`Run queued backups and retry
interrupted jobs`); you can also queue a saved project while offline (`Queue
saved project for offline backup`). Queued intent does not freeze the project: explicit retry backs up the latest saved
files and applies the open editor save/conflict gate. Uploads carry a durable queue
operation tag; interrupted uploads are restored and compared before avoiding a duplicate.
After backup setup, WrOS can upload automatically after saved changes and ten
minutes without editing. New automatic backups run at most hourly; failures have
separate delayed retries. Enabled readable Drive sync also runs in the background.
Interrupted temporary staging can need manual removal from
the private backup state directory after a hard kill or power loss.

The supported project limit is 5 GiB, 100,000 entries and 64 directory levels;
repositories with over 1,000 snapshots require external Restic maintenance.
Symlinks, special files and linked Git worktrees are refused rather than silently
omitting external content. Ordinary self-contained Git history is included.
This is project-content recovery: Unix ownership, permissions, extended attributes
and hard-link identity are not part of its manifest guarantee. Private credential
files are protected by per-user permissions; a separate encrypted credential vault
and complete native account lifecycle are still open under issue 28.

## Google Drive connection

In release builds with WrOS's Google clients, open Settings › Backups and accounts
› Google Drive and choose Link Google Drive with your phone. Scan the QR code and
approve. The manual rclone procedure below remains available when phone linking
is unavailable.

On a trusted computer with rclone installed, run `rclone authorize drive`, approve
access in the browser, and paste **only the returned authorization JSON** into
WrOS's **Connect Google Drive** field. The native field is masked and Escape
discards it. Keep this response out of notes and messages, and clear the clipboard
after connecting. WrOS validates the connection with Google's quota endpoint
before replacing its dedicated private rclone configuration. Existing credentials
survive failure. Rclone owns refresh-token handling. Its default Drive
authorization requests Drive access; use a dedicated Google account if that
scope is unsuitable.

The WrOS console has no clipboard to paste from. Instead, save only that JSON
as `wros-drive-token.json` on a USB stick labelled `WROS-UPDATE` and choose
**Connect Google Drive from a file on a USB stick**. WrOS mounts the stick
read-only through the update helper and fills in the path, or you can type the
path of any file you can read. The backup helper reads the file as you, at most
32 KiB, refuses symbolic links and never shows its contents. A Windows editor's
byte-order mark and line endings, and a `token = {...}` line copied from an
existing `rclone.conf`, are accepted. Validation is the same as for a pasted
response. Delete the file from the stick afterwards. A token made with your own
rclone `client_id` will not refresh here; authorize again without one.

Use a destination such as `drive:WrOS-Backups`. Restic encrypts content and
snapshot metadata before rclone transmits repository objects. Active manuscripts
remain local; no Drive filesystem is mounted. Refreshing a Drive snapshot list,
creating a repository, backing up or restoring explicitly accesses Google.
Use **Verify Google Drive connection** to check provider reachability and detect
expired or revoked grants (`reauthorization-required` vs `offline`), **Reauthorize
Google Drive** to replace credentials atomically, or **Disconnect Google Drive
and remove local credentials** to attempt an overwrite and unlink `rclone.conf` locally
while keeping manuscripts and recovery keys intact. Revoke access through your
Google account's connected-app controls when needed; local credential removal
alone does not revoke a provider grant or guarantee secure deletion on SSDs or
copy-on-write filesystems. A real account,
provider interruption/refresh/revocation and cross-device Drive restore still
require live acceptance; local and synthetic-provider tests do not establish them.

## Readable copies in Google Drive

Encrypted backups cannot be read in Drive. To also keep plain Markdown copies there,
connect Google Drive, open the project and choose **Sync this project with Google Drive
(readable files)** in Settings › Backups and accounts › Backups. Anyone with access to the Google account can
read those copies. While on, the Backups screen shows the last result ("Synced 14:02 ·
1 up, 0 down, 0 deleted"), **Sync now**, and **Stop syncing this project**, which leaves
the Drive copies in place.

Drive keeps earlier versions when WrOS updates a file. Look under **Manage versions** in Drive.
If you change a scene here and on Drive, WrOS puts the Drive copy beside yours. If it has a
shared version to compare and the edits are in different paragraphs, WrOS merges them
automatically and moves the extra copy to the Trash. It waits if the open project has unsaved
edits. If the changes clash or WrOS has no shared version, the copy stays beside yours for review.
WrOS asks before deleting more than five files or deleting files when one side is empty.
Choose **Sync and delete … files** only if you meant to delete them.

## Commonplace backup and recovery

Open **Settings › Backups and accounts › Backups** and select **Create
encrypted backup of Commonplace**. After a saved change and ten quiet minutes, Commonplace
can back up automatically to the connected repository. Its schedule and
snapshot list are separate from the manuscript's.

The helper pins checked journal and checkpoint files and SHA-256 media with
hard links. It verifies an encrypted snapshot by streaming its contents back
through Restic. The Markdown copies, SQLite cache and local device identity
stay outside the snapshot.

Select a Commonplace snapshot and choose a new folder. Restore checks the files
before publishing the folder, then assigns a fresh device ID. Use
`grimoire wros outline list FOLDER` to find a note ID and
`grimoire wros outline show FOLDER NOTE-ID` to read it. Close the writing app
before running `grimoire wros outline recover FOLDER NOTE-ID`. It copies the
selected note's text into a new note under Today. Restore keeps the old
history in the isolated folder.

## Maintenance CLI

`grimoire wros backup status` reads local configuration without provider access.
`list` explicitly refreshes snapshots; `create REPOSITORY` initializes a new
repository; `connect REPOSITORY KEY_FILE` connects an existing one;
`snapshot PROJECT` backs up an already saved project; `restore SNAPSHOT NEW_FOLDER`
restores a selected full snapshot ID; `export-key NEW_FILE` retains a recovery
copy, `queue PROJECT` records saved-project backup intent in the offline queue, `run-queue`
executes pending queued backups with interruption-safe deduplication,
`clear-queue` clears pending queue entries, `check-google` verifies Google Drive
credentials, `disconnect-google` scrubs and removes local Google credentials,
and `unlock` removes stale locks. Close the editor before CLI snapshots;
native snapshots enforce the editor save/conflict gate themselves. Tokens and
password values are never command arguments.

Maintained contracts: [Restic rclone backend](https://restic.readthedocs.io/en/v0.18.0/030_preparing_a_new_repo.html#other-services-via-rclone),
[Restic restore](https://restic.readthedocs.io/en/v0.18.0/050_restore.html),
[rclone Google Drive](https://rclone.org/drive/).
