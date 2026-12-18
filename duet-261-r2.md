# Duet: CodeRabbit's re-review of PR 261 (catalogue review and PDF reader), round 2

Your PR 261 fixes (8048fd1e) passed our full local check (the 27 failures in your run were all setup-only) and CodeRabbit resolved 7 of 8 threads. Its re-review found 1 inline minor and 3 review-body minors, 2 architecture findings, and kept the M4A thread open. Fix them in place on `neon/sweep-r145-dev`, same rules as last time: new commits, no force-push, no merge, no CodeRabbit tags, no PR comments. One commit per fix (`Fix CR261-<comment id>: <what>`), a test that fails without it, help in the same commit. Stop and report any saved-format change.

## Still open: 4967621038, generic-brand M4A versus MP4 video

CodeRabbit's reply to your fix:

`@j5cfk7qm49-web` Generic-brand audio now passes the header check, but video can pass it too. For example, an [MPEG-4 video](https://stackoverflow.com/questions/33219015/ffmpeg-creating-mp4-vs-mp4) can use `isom` with compatible brands `isom`, `iso2`, and `mp41`. If renamed to `.m4a`, it passes `is_audio_mp4_ftyp`.

The check needs track-level information to distinguish that video from generic-brand audio. Please add a regression test for both. I’m not marking the finding as addressed yet.

Claude's note: read the `moov/trak/mdia/hdlr` handler type within the existing header-read bound: accept when there is a `soun` track and no `vide` track, refuse otherwise (and refuse when the bound runs out before `moov` is found, as today for unknown brands). Test both a generic-brand audio file and a generic-brand video renamed to .m4a.

## Architecture findings (CodeRabbit, whole-PR)

· Study owns the writer’s version choice, but an intermediate refresh can…

Study owns the writer’s version choice, but an intermediate refresh can discard that choice before Study needs it to recognize a supersession. If the writer edits a numbered text/card-set pick and sync replaces it before the next refresh, Study keeps the draft and requires a fresh pick or B. If an unrelated version arrives first and the same item refreshes while the chosen pair is still offered, Study clears both the exact card-set preference and the provenance of the pick. When sync later removes that pair, ordinary Save can resolve the refreshed conflict with the old draft. The store checks the versions Study passes on that save, not whether the writer chose to rebuild after the original pick disappeared. The merge base did not provide the explicit-choice protection; this is a gap in the new protection, not a new way to bypass the store’s snapshot check. Keep pick provenance separate from eligibility to save the exact card set, so editing a draft does not itself require B while its version is still offered.

   · The shared PDF permit can now stop an attachment review’s text check before…

The shared PDF permit can now stop an attachment review’s text check before the requesting open succeeds. When an open encounters a registered background scan, it signals that scan before the wait checks for cancellation and before the new helper is started and verified. If the requester cancels after the signal or its open fails, the old scan can still retire and publish an incomplete check. Neither the permit waiter nor the staged review resumes the remaining pages. At the merge base the same contention returned Busy without stopping the existing scan. Giving an active open priority is intentional; the separate loss is that a failed or abandoned open can also leave the earlier review without its completed text classification. The file and metadata already obtained remain available, and the review reports the incomplete check. Restaging can initiate a fresh check; retrying the separate open does not recover it.

## 4975941299: **Preserve XMP after nested dictionaries inside arrays.**

`src/pdf_reader/worker.rs:814`

** Minor** · **Functional Correctness** · **Quick win**

**Preserve XMP after nested dictionaries inside arrays.**

PDF detail suggestions disappear for this catalog:

```text
]) >>] /Metadata 2 0 R >>
```

The new lookup exposes a bug in `skip_pdf_value` at src/pdf_reader/worker.rs:1078-1092. Its array branch treats the second ``, then treats the literal `]` as the array end. The lookup reaches the nested dictionary's `>>` and returns `None`.

The previous lookup finds object 2 for this input. The new path returns successful empty XMP, which prevents fallback scanning (src/pdf_reader/worker.rs:1183-1185, src/pdf_reader/worker.rs:1228-1230).

Handle nested dictionaries as complete values in the array branch. The dictionary branch already consumes both opening `<` bytes. Add this catalog as a regression fixture while retaining the string-reference test.

### Review body: Scroll to the row that owns the End caret.

src/app/read/pdf.rs, lines 1469 · Functional Correctness · Minor · Quick win
In a fitted pane with one visible text row, End can hide the caret. The new eol_row keeps the caret on the preceding row, but Line 1469 scrolls to the next row at the shared soft-wrap boundary. Rendering then draws the caret above the viewport.
Use sel.caret_row(page) here. This preserves the new End/Home behavior and still lets Right enter the next row.

Commit as `Fix CR261-review-end-caret: …`.
### Review body: Add the changed End/Home behavior to the key reference.

assets/help/42-read-a-pdf.md, lines 98–99 · Maintainability & Code Quality · Minor · Low value
Writers who use Every key cannot find this selection-mode behavior there. Add it to the PDF section of assets/help/24-every-key.md, which currently describes Home and End only for page movement and panning.
Based on learnings, a change to “A key” must update “24-every-key.md, and the topic for the pane or box it works in.”

Source: Learnings

Commit as `Fix CR261-review-key-reference: …`.
### Review body: Clarify that the credential warning covers authority userinfo.

assets/help/18-compile.md, lines 35–37 · Functional Correctness · Minor · Low value
WrOS still sends query parameters such as ?username=alice&password=[REDACTED]. The current example shows credentials before @, but “a user name or password in it” can suggest broader protection. State explicitly that the rejection covers credentials before @, not credentials in query parameters.

Commit as `Fix CR261-review-credential-help: …`.
