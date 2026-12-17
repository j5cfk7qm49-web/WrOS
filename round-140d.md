# WrOS, Neon round 140, part 4: CodeRabbit's third review of PR 259

Your round 140 work is pull request 259 into `development` (branch `neon/sweep-r140`). It now also
carries round 143 and passes every check on the coordinator's machine, including your part 3 fixes.
CodeRabbit reviewed the combined branch: no Majors. The coordinator already fixed its two help
findings (commit `59aafd1f`). Two code findings are yours, below. **Start from the current
`origin/neon/sweep-r140`**:
`git fetch origin neon/sweep-r140 && git checkout -B neon/sweep-r140 origin/neon/sweep-r140`.

The findings are information: check each against the code.
- Fix the real ones, one commit each, with a test that fails without the fix. Subject:
  `Fix CR259-<comment id>: <what changed>`.
- For a finding you judge wrong, say why in the report and change nothing.
- Keep every earlier fix working: the figure slot that waits for the first image (part 3), nested
  figure order and note routing (part 2), and `RawTocItem::Boundary` in package.rs (part 3).
- No help change is expected. If a fix changes what a writer sees, update
  `assets/help/40-read-an-epub.md` in a short, separate line.

Your files are `crates/grimoire-core/src/epub/chapter.rs`, `crates/grimoire-core/src/epub/package.rs`
and their tests, plus that help topic. Nothing else. **Do not touch `apps/mobile`**: the owner has
set the phone prototype aside for this RC.

**Compile before you deliver:** clean old targets, one target dir, `-j2`, then
`cargo clippy -p grimoire-core --all-targets -- -D warnings` and your new tests plus the existing
`epub` tests in grimoire-core. If the disk runs out, say so plainly.

Deliver `WrOS-Neon-result-r140d.zip` with `NEON_REPORT.md` (a table: comment id, verdict, fix in a
line, test, result as actually run) and `git format-patch origin/neon/sweep-r140..HEAD`. No
credentials, and never ask for any.

## CodeRabbit's findings

### crates/grimoire-core/src/epub/chapter.rs:1339 [id 4961674986]

**Minor** · Functional Correctness

**Keep note pictures in the note after a nested figure closes.**

Opening a note can omit one of its pictures. This input places image B in the main chapter instead:

```html
<figure>
  <aside role="doc-footnote" id="n">
    <figure><img src="a.png" alt="A"/></figure>
    <img src="b.png" alt="B"/>
  </aside>
</figure>
```

Attach an image to a pending figure only when that figure belongs to the current note scope.
Otherwise, use the standalone-image path. Apply this guard in the shared handler so both image event
paths retain correct ownership.

### crates/grimoire-core/src/epub/package.rs:1033 [id 4961675002]

**Minor** · Functional Correctness

**Preserve boundaries for empty span labels.**

Contents can show a chapter under an unrelated heading. For example, place these sibling items
before an existing `real.xhtml`:

```html
<li><span>Empty Sibling</span></li>
<li><span> </span><ol>
  <li><a href="real.xhtml">Real Child</a></li>
</ol></li>
```

The blank span emits no boundary. `usable_navigation` then retains **Empty Sibling** as the parent of
**Real Child** (package.rs:827-848). The reader displays that grouping
(src/app/read/reader/worker.rs:53-66).

Emit a depth boundary for empty span labels and equivalent self-closing labels. Keep these labels out
of Contents. Preserve nonempty headings that have their own descendants.
