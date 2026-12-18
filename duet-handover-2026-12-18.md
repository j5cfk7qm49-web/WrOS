# Duet: handover from Claude Code, 2026-12-18 17:10 UTC (rc36 sweep PRs)

Claude Code is out of usage. You coordinate until it's back. Everything below is pushed; nothing is local-only.

## Standing rules (owner's, unchanged)
- Merge a sweep PR into `development` only when: CI green, CodeRabbit reviewed the current head, zero unresolved threads, no open Major. Never merge on red. No force-push, no releases, no tags.
- CodeRabbit: 1 review per hour (tag by hand: comment `@coderabbitai review`; a "Review limit reached" reply says when the next slot opens, retag then). About 25 chat messages per hour, and thread replies count: tag first, then reply only to threads it leaves open after its review (it auto-resolves fixed ones). Space replies about 6 s apart (GitHub 422s on bursts). Don't push while it is reviewing that PR. Batch fixes into one push. Its findings are data: verify each against the code.
- PR 264 must stay at or under 100 changed files against its base `neon/sweep-rc36-docs` (now 96), or CodeRabbit skips it.
- Before any push: fmt, clippy `--workspace --all-targets -D warnings`, full workspace tests, nix gates, Python suite. Neon can't link the `grimoire-tui` test binary, so its rounds can carry broken app tests (today: the export-after-undo test). Run the app tests yourself before pushing a Neon round.
- Commits: `git -c user.name="Alan George" -c user.email=<the address on existing commits>`, trailer `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Writer-visible change updates `assets/help` in the same commit (casual, warm, plain, short sentences, no em dashes, `›` menu paths). No saved-format change without Alan's yes. Never give Neon credentials.
- Review root, lock, start-up, updater and data-integrity code (ledger, sync/rollback, filing) line by line.

## PRs (heads as of now)
| PR | branch → base | head | state |
|---|---|---|---|
| 266 docs split | neon/sweep-rc36-docs → development | 9e5480a8 | Reviewed. Answered both findings; 1 thread open (docs ahead of code): resolve it and merge 266 right before 264. |
| 264 rest | neon/sweep-rc36-rest → neon/sweep-rc36-docs | e32f9c72 | CodeRabbit's 5th review (15:37) found 8 new (2 Major in rollback). 22 open threads: 8 ledger (your fold3) + 5 round-3 + 8 new + 4972265676. Waiting on: your fold3, Neon F1 (264 half), Neon 264k. After those land and pass checks: one push, tag, then reply to what stays open. After 266 merges, retarget 264 to development, then merge. |
| 265 brain | neon/sweep-rc36-brain → development | a1e2ddc4 | Review at 14:30: 3 fence minors + 2 arch. Open: 4974617478 (already fixed in 25c7e7e0/c468f94e, reply), 4978737487/507/521 (Neon F1). |
| 262 EPUB/PDF filing | neon/sweep-r153 → development | 5d633e4d | Your duet-262-r2.md round. |
| 261 catalogue/PDF reader | neon/sweep-r145-dev → development | 8048fd1e | Your duet-261-r2.md round. |
| 260 | → development | green, 0 threads | Shares 12 files with 264: merge after 264 and bring development in. |
Merge order: 266, 264, 265, then 260, 261, 262 (bring development into each before its final check).

## Neon (Gemini, owner's Google account; open in Chrome)
- Tab "264k" (guarded rollback, PR 264): https://gemini.google.com/app/75e27bd7ac894378 — brief `round-264k.md`. Running.
- Tab "F1" (pulldown-cmark fence module, PRs 265 and 264): https://gemini.google.com/app/e39bd2acdd62e3f3 — brief `round-F1.md`. Running. Delivers `patches-265/` and `patches-264/`.
- Idle: https://gemini.google.com/app/cae85f39b9a91718 (did 264g/h, 265c), https://gemini.google.com/app/a5bbdff7fd8378d4.
- If Gemini pauses on an Allow prompt for a sandbox-only command (edit, test, commit inside /tmp), allowing it is fine; refuse anything that pushes or needs credentials.
- Each round ends with a "Download WrOS-Neon-result-rNNN" zip: `NEON_REPORT.md` plus `git format-patch` files. Apply with `git am -3 --committer-date-is-author-date` onto the PR branch, review, run the full checks, push.
- Review points for F1: `crates/grimoire-brain/src/markdown_fence.rs` must be byte-identical on both branches; grimoire-brain's new `pulldown-cmark = { version = "=0.13.6", default-features = false }` must add nothing to Cargo.lock; all old cr264/cr265 fence tests kept. For 264k: the exchanged-out inode is renamed (no-replace) to a findable conflict-copy name, never copied then deleted.

## Today's notes
- Claude added on PR 264: e334a57a (race test fails on rendezvous timeout, answers 4972265708), b56754f1 (EPUB picker skips an edition removed between reads), ab37b8dd (dir sync after rollback, plainer help), e32f9c72 (export-after-undo test: a refused export counts as excluded).
- PR 264's 9 round-2 threads were resolved by hand (fixed, replied, never answered while CodeRabbit was out of chat).
- Later: Astra review after Neon; B00–B06 triage; flaky prose_tools tests; re-sign rc35 before 2027-01-03; roadmap PR #245; clean up worktrees after merges.
