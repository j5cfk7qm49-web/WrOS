# WrOS, Neon round 265c: CodeRabbit's third look at PR 265 (Brain)

Your 265b fixes are pushed. CodeRabbit resolved most threads; three small things remain.

**Start from:** `git fetch origin neon/sweep-rc36-brain && git checkout -B neon/fix-265c origin/neon/sweep-rc36-brain`.

Same rules as 265b: check each against the code (CodeRabbit is sometimes wrong), one commit per finding `Fix CR265-<comment id>: <what>`, a test that fails without each behaviour fix, help in the same commit (casual, warm, plain, short sentences, no em dashes, menu paths with `›`). Off limits: saved formats, `graph/bundle/`, `storage.rs`, `nixos/`, `apps/mobile`, new dependencies.

**Building:** `cargo check -j2 -p grimoire-brain --all-features --tests` and `cargo clippy -j2 -p grimoire-brain --all-features --tests -- -D warnings` (`CARGO_TARGET_DIR=/tmp/target-265c`, `CARGO_INCREMENTAL=0`, debug info off) only if `df -h /` shows at least 2 GB free, plus `cargo fmt --all --check`. Run the tests you touched. Delete the target dir before packaging.

Deliver `WrOS-Neon-result-r265c.zip` (Python's `zipfile`) with `NEON_REPORT.md` (comment id, verdict, fix, test) and `git format-patch origin/neon/sweep-rc36-brain..HEAD`. No credentials.

## 4973522811 (still open): make frontier construction resumable inside one operation

`crates/grimoire-brain/src/graph/edges/replay.rs`, your `ComputeTips` stage from 265b.

CodeRabbit: "A rebuild can still pause during frontier construction. The new stage charges one unit per operation, but processes all of that operation's dependencies before checking cancellation. It also clears the accumulated `tips_non_tips` set in one uncharged step. Please make dependency processing and cleanup resumable, and test a high-fan-in history."

Charge one unit per dependency and keep a cursor inside the current operation's dependency set, so a budget or cancel can stop between dependencies and resume there. Release `tips_non_tips` without an uncharged full pass (for example `std::mem::take` and drop, or clear it as part of the charged walk). Test: one operation with many dependencies (say 200), budget 1 and a mid-step cancel, then run to completion and check the tips match `CausalGraph::tips()`.

## 4974617498: keep exported child links outside code after HTML blocks

`crates/grimoire-brain/src/graph/markdown/render.rs`, your HTML tracking from 265b.

A root body that ends with a completed fence, then a `<div>` block containing a line of three backticks, then a blank line, still gets a stray fence appended, which wraps the child bullets in code. Your tracker knows comments and raw-text elements (`<pre>`, `<script>`, `<style>`, `<textarea>`) but not the CommonMark HTML blocks that end at a blank line (block-level tags like `<div>`, `<table>`, `<p>`, `<details>`, and any complete open or closing tag alone on a line). Track those too, keep the repair for genuinely unfinished fences, and add this `<div>` case beside the `<pre>` test.

## 4974617478: remove the deleted-note recovery route that doesn't work

`assets/help/44-outline-connections.md` and the connection message it describes.

For a note deleted on another device, `Enter` on its connection says "Restore it from Unfiled or with Ctrl-Z where it was deleted." Unfiled lists only live notes, so a deleted note never appears there. Find the message in the code, check what really recovers a deleted note, and make the message and help say only that (likely just `Ctrl-Z` on the device that deleted it). Test the message text if a test covers it.
