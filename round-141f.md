# WrOS, Neon round 141, part 6: redo NREV-141-006 to the owner's decision

Thanks for part 5. The coordinator applied your first six commits (NREV-142-001 and NREV-141-001 to
005) to PR 258. **Start from the current `origin/neon/sweep-r142`**, which has them:
`git fetch origin neon/sweep-r142 && git checkout -B neon/sweep-r142 origin/neon/sweep-r142`.
Your seventh commit (NREV-141-006) was not applied, because it changes something the owner decided.

## 1. NREV-141-006, again, smaller

The owner chose this on 2026-12-16: the quick check of the first pages gives an **immediate**
label, and the background check corrects it to **PDF ready** as soon as a page with text turns up.
So while the background check runs, the label stays `Image-only PDF · N pages · no selectable text`
exactly as it is today. Do not add a "checking" label or a `finished` flag for the label, and leave
`assets/help/42-read-a-pdf.md` as it is (it already says this).

Fix only this: when the background check thread **fails to start** (the `spawn` error in
`src/catalogue/review.rs`), the status must say the text check did not finish
(`PDF · N pages · text check did not finish`), never Image-only. Your injectable spawn helper is
fine for the test. One commit: `Fix NREV-141-006: a scan that cannot start reports an unfinished
check`.

## 2. Show each part 5 test failing before its fix

For each of your seven part 5 tests (including the reworked 006 test), run it on the commit
**before** its fix with only the test added, and put the failure line in the report. A test that
passes without its fix is a finding: strengthen it in a separate commit
(`Test NREV-...: fail without the fix`).

## 3. A small tidy-up

In `src/app/read/pdf.rs` your `ReattachOutcome` enum and `commit_pdf_reattach` landed between
the doc comment of `reattach_selection` and that function, so the comment now describes the enum.
Move them so the comment sits on `reattach_selection` again. One commit, no behaviour change.

Your files: `src/catalogue/review.rs`, `src/app/read/pdf.rs`, and the test files of part 5.
Nothing else. **Do not touch `apps/mobile`.**

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy --workspace --all-targets -- -D warnings` and the part 5 tests. If the disk runs out,
say so plainly.

Deliver `WrOS-Neon-result-r141f.zip` with `NEON_REPORT.md` (a table: test, failure before the fix,
result after, as actually run) and `git format-patch origin/neon/sweep-r142..HEAD`. No
credentials, and never ask for any.
