# Duet: CodeRabbit's re-review of PR 262 (EPUB and PDF filing), round 2

Your PR 262 fixes (5d633e4d) passed our full local check (every test, gates, Python suite) and CodeRabbit resolved 8 of 10 threads. Its re-review found 2 new majors in the EPUB move, 3 minors, and 3 architecture findings, and kept two of your earlier threads open. Fix them in place on `neon/sweep-r153`, as before: new commits, no force-push, no merge, no CodeRabbit tags, no PR comments (Claude Code replies and paces CodeRabbit).

Per fix: one commit `Fix CR262-<comment id>: <what>`, a test that fails without it, help in the same commit (casual, warm, plain, short sentences, no em dashes, menu paths with `›`). Stop and report any fix that needs a saved-format change (EPUB or media intent records included): Alan decides. Same checks as last time; say which failures are setup-only.

Notes from Claude's review: keep hashing off the desk thread (that was the point of 2d9bd29c). For the late-replacement unlink, the usual shape is to rename the source entry to a private name in the same directory with `renameat2(RENAME_NOREPLACE)`, check the detached inode, and only then unlink it, or put a mismatched entry back or aside. Both callers need it. Linux-only is fine in this code.

## Architecture findings (CodeRabbit, whole-PR)

· An EPUB move now publishes from the verified descriptor, but cleanup still… Also flagged inline.

An EPUB move now publishes from the verified descriptor, but cleanup still removes the old entry by name. If an outside filesystem operation replaces that entry after the final identity check but before removal, WrOS can delete the replacement rather than the inode it checked. If that was the replacement's only link, restarting or replaying the publication cannot recover its bytes. The existing regression test covers a replacement before the final check, which WrOS preserves. Under a late replacement, the merge-base rename could move the wrong file, but its no-replace rename retained the bytes; the new unlink introduces a deletion outcome.

   · Opening a previously filed EPUB can now commit a whole-edition update…

Opening a previously filed EPUB can now commit a whole-edition update without settling pending PDF filing work for that edition. If a PDF attach commits but its media intent remains after cleanup fails, opening the EPUB in the same running Library can refile it when its filing metadata and readable name are gone but its verified backup and filing history survive. EPUB open checks only the EPUB intent. Its commit changes the fingerprint the media intent needs; on restart, media recovery rejects the edition before retrying cleanup, even after the original filesystem fault is fixed. Under the same conditions, the merge base returned the verified EPUB without the new edition write. Both publication paths need to honor outstanding recovery before changing the same edition.

   · The new EPUB move protocol leaves an intermediate state that the previous…

The new EPUB move protocol leaves an intermediate state that the previous implementation cannot recover. An interruption after the destination link is synced but before the source link is removed can leave both names pointing to the expected inode while the journal still holds the old edition. The new build can roll that state back. The merge-base build can parse the unchanged marker but treats both names being present as a conflict and aborts Library startup. The older atomic rename did not create this intermediate state. A rollback after interruption therefore needs successful recovery on the new build first.

   · A pending EPUB intent now controls access to unrelated PDF operations in a…

A pending EPUB intent now controls access to unrelated PDF operations in a running Library. If EPUB marker cleanup keeps failing, PDF preflight returns that error before looking up the requested attachment. Read and Outline cannot start the worker even for a healthy stored PDF, and Drop Inbox cannot acknowledge an existing PDF copy. Media import also stops at this gate. The merge base already checked both intents on startup, but its live media paths did not depend on EPUB cleanup. The write gate protects against a conflicting successor edit; the same gate on an unrelated PDF read extends the outage beyond that edit.

## Still open from last round

### 4968535290: report a same-size readable copy mismatch

CodeRabbit's reply to your fix:

`@j5cfk7qm49-web` The PDF-opening regression is fixed, but the mismatch report is incomplete.

In `crates/grimoire-brain/src/bounded_store/filing.rs`, Line 257–260 reports `READABLE_COPY_DIFFERS` only when the separate readable copy has the wrong size. If its bytes change without changing its size, `ensure_media_available` returns `None`. The worker verifies only the backup, so the readable-copy mismatch goes unreported.

Keep hashing off the desk thread. Check the separate readable copy in cancellable background work, and add a same-size corruption test. The verified backup must still open, and the readable copy must remain unchanged.

### 4968535229: help promise for readable names

CodeRabbit's reply to your fix:

`@j5cfk7qm49-web` The help still overstates what opening does. If a file with different bytes occupies the recorded EPUB path, `open_epub_file` returns an error. **Find the EPUB again…** then selects a free name.

Please distinguish that repair from automatic refiling when the filing metadata is missing in both help topics. I’m not marking the finding as addressed yet.

## New findings

### 4975348088

`crates/grimoire-brain/src/bounded_store/epub.rs:1326`

** Major** · **Data Integrity & Integration** · **Heavy lift**

**Do not unlink a replacement that arrives after the inode check.**

An outside writer can lose a file during an EPUB move. The check at Line 1323 and the unlink at Line 1326 are separate operations. If another process replaces the source between them, `remove_file` deletes that replacement, not the checked EPUB. The publication lock does not coordinate that outside process.

Atomically detach the source entry into a private name before deciding whether to remove it. Preserve an entry that does not match the expected inode. Apply this protection to both callers of this helper. The destination must still receive the verified EPUB descriptor.

### 4975348100

`crates/grimoire-brain/src/bounded_store/epub.rs:1349`

** Major** · **Stability & Availability** · **Quick win**

**Allow committed replay when a move preserved a source replacement.**

Commonplace can fail to reopen after a move that correctly preserved an outside replacement. The new move can complete with the verified EPUB at the destination and an unrelated file at the old source. Committed replay must accept that state.

Check the verified destination before rejecting an unrelated old source during committed replay. Keep strict checks when the required destination is absent.

### 4975348106

`src/app/outline.rs:2136`

** Minor** · **Functional Correctness** · **Quick win**

**Keep the readable-copy warning after switching views.**

When **Open source** opens the saved PDF from unpaired Outline, the writer does not see the mismatch warning. Line 2136 assigns the warning before `switch_desk_view`, which clears `self.msg` at src/app/outline.rs:1286.

Preserve the warning through navigation. Do not overwrite an error if the view switch fails.

### 4975348115

`src/app/read/pdf.rs:377`

** Minor** · **Functional Correctness** · **Quick win**

**Return the readable-copy notice from the reattach path.**

`open` returns `Some(READABLE_COPY_DIFFERS)` when the readable copy differs. `open_for_reattach` drops that value at line 160 (`self.open(...)?;`). The outline caller then returns `Ok(Ok(None))` at src/app/outline.rs:2122. The writer reattaches without seeing the notice. The reader still opens the verified backup, and the readable copy stays unchanged, so only the notice is lost. The `open_at_source` path at src/app/outline.rs:2100-2102 already returns its note, so this path is the only one that drops it.

Change `open_for_reattach` to return the note, and make the outline caller return it. Both edits are needed. Changing only `pdf.rs` leaves src/app/outline.rs:2122 returning `None`.

### 4975348052

`assets/help/22-on-disk.md:62`

** Minor** · **Functional Correctness** · **Low value**

**Distinguish an occupied recorded path from lost filing metadata.**

A writer whose saved readable path contains an unrelated file gets an error when opening the EPUB, not the free name promised here. Opening propagates the verification error before reaching the missing-metadata recovery branch.

Limit the automatic free-name promise to recovery with missing filing metadata. For an occupied recorded path, direct the writer to **Find the EPUB again…**, which can restore the EPUB under a free name.
