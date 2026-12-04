# EPUB reading and side-by-side views in rc36

## For the owner

Open a book from **read** and keep reading when the laptop is offline. Add an EPUB from this
laptop, a USB stick or Google Drive. WrOS keeps its own local copy under Commonplace, so you can
unplug the stick or sign out of Drive. An EPUB you already attached to an edition opens from that
edition. When a file is new, you can add it to an edition you already have or make a new one
from the book's details.

The book wraps to fit the screen. Jump to a chapter from its contents, search for words in this
book, open a footnote and return to the paragraph you were reading. WrOS remembers where you
stopped and lets you name places you want to find again. Headings and emphasis come through.
Figures show their captions or alternative text, and tables can be read row by row. WrOS tells
you if a book is locked with DRM or needs a fixed-page reader.

Keep your draft on the left and put the book, your project notes from Outline, or Study on the
right. Both sides are part of the same writing session. Pick the companion from the View menu
or Find anything. Focus mode gives the current side the whole screen, then brings the pair back
when you leave it. Each project remembers its own pairing. On the text console you can read and
write in turn, with your place kept in both.

To use a passage in an essay, leave the writing cursor where you want it, select the words in the
book and choose **Quote into draft…**. Check the passage, source and any printed page number
before inserting. The quote and its citation go in together and one Undo removes them from the
draft. The essay can still export its MLA 9 citation and Works Cited after the EPUB is gone.

This is a proposal for your review. The questions at the end cover the choices that affect how
you would use it.

## Design

### Scope and starting point

RC36 takes the EPUB reader and pairing from [the roadmap](../../ROADMAP.md) and [#190](https://github.com/j5cfk7qm49-web/WrOS/issues/190).
RC37 takes PDFs with text and the Library and Drive work, including the drop folder, metadata
rules and renaming. RC38 takes the deeper Outline work. The existing **read**, **Outline** and
**Study** views are the entry points now. Retain the Commonplace work, edition and media
identities from the [earlier design](2026-11-22-brain-library-review-design.md#reader-stage-4).
The [PDF research](2026-11-22-pdf-reader-ocr-research.md) informs resource limits and anchor
design. It needs its own page geometry later. The existing
[EPUB export](../../EPUB_FOOTNOTES.md) supplies a round-trip fixture.

Keep the EPUB parser and logical text model in a WrOS-owned core module, reader state and input
in WrOS-owned app modules, and native presenter wiring in the WrOS display layer. Use the
existing product surfaces through small hooks in shared Grimoire files. A reader cursor and
text selection belong to the book view. The existing Write editor and manuscript outline
remain the Write view, including its editable second document and its layout slots.

### Get a book and keep it offline

- In **read**, Enter on a work opens its editions. Enter on an edition with one EPUB opens it.
  For several EPUBs show a file picker with the original names. With none, offer
  **Add an EPUB…**. Put the same action in File while in read and in Find anything.
  Keep the existing full-path attachment route (`m`) available in editions.
  From the works list, **Add an EPUB…** offers an existing edition or a new work and edition,
  prefilled with the package title, creator and available publication data. Show the original
  filename as a title suggestion if the book has no title. Let the writer correct proposed
  details before confirming. An existing edition retains the writer's metadata.
- **This laptop** browses local folders. **USB stick** uses the existing read-only import mount
  and path containment checks. Hold the mount until the copy completes or cancels, then release
  it using the existing helper. A removed stick reports what happened and leaves the reader
  and catalogue as they were. Scope the EPUB picker to regular files, check the opened file
  descriptor, and keep symlinks, devices and paths outside the selected import root out.
- **Google Drive** offers a deliberate one-book copy from the linked account's existing
  `WrOS` folder and its subfolders. The writer can put an EPUB there using Drive. Reuse the
  existing user-session Drive service, account and file browser infrastructure. The current
  `drive-books` and `drive-materialize` operations are project-specific. Add a bounded file
  listing and streaming download in that service for this picker, scoped to the selected
  file under `drive:WrOS`. Reject ambiguous names and escaped paths. Show progress and Cancel.
  If unlinked or offline, say so and keep the local and USB choices present. Reopening a book,
  searching and quoting use the local copy. Drive watching, publishing files back to Drive and
  library sync belong to later RCs.
- Use the existing `PagedBrain` library root, normally `~/Documents/Commonplace`. The media is
  an immutable `files/<sha256>` object with a `MediaKind::Epub` reference on an edition.
  Reuse the SHA-256 identity, verified deduplication and atomic no-clobber publication in
  `grimoire-brain::library`. Stage, hash and preflight the exact bytes before attaching
  them. Keep 512 MiB free on the destination filesystem for the appliance and the writer's
  work. Cancel, source change, low disk space, invalid data or a project switch during
  confirmation leave no published attachment. Commit any new work, edition and attachment
  together in Commonplace. If the file was published just before a failed catalogue commit,
  clean up the new unreferenced object only under the Commonplace publication lock with a
  fresh reference check. Commonplace's existing encrypted
  backup takes its store and media. The project shelf remains for writing projects.
- Apply the same open-time check to EPUBs attached by earlier versions. If a local file is
  missing or its bytes differ, offer **Find the EPUB again…** and accept the original hash to
  restore it. A different EPUB can be attached as another file, with its own reading position.

### From EPUB to terminal cells

Check the EPUB media type and open an EPUB 2 or 3 reflowable publication by reading
`META-INF/container.xml`, the OPF manifest and the spine.
Use the EPUB 3 navigation document or EPUB 2 NCX for Contents. Fall back to named headings
and spine order when the navigation is absent or unusable. Start with the linear spine and
make supplemental items available through valid contents or inline links. Reject a
fixed-layout-only book with “This EPUB uses fixed pages. Open a reflowable EPUB in WrOS.”
For a mixed book, mark unsupported sections in Contents and allow the writer to pass them.

Build a logical, versioned text stream per spine item with paragraph boundaries, semantic runs
and mappings to XHTML nodes. Layout makes a projection of that stream for the current window,
including grapheme boundaries, display cells and a reverse map for hits and selection.

| Content | Presentation |
|---|---|
| Paragraphs, headings, lists and quotes | Wrap prose at word opportunities, with paragraph spacing, bold headings on their own lines and indented lists and quotes. Keep hard line breaks and bounded preformatted text readable. Fall back to a grapheme break for long tokens. |
| Emphasis and links | Map semantic strong and emphasis to Ratatui bold and italic. Use the existing Unifont overstrike and italic lean in native pixels. Underline navigable links. Only links resolved into the same EPUB are actionable. |
| Notes | Follow local note targets marked by EPUB semantics or DPUB-ARIA, including WrOS's export. Show a wrapped, scrollable note with its own title. Use the recorded origin to return after a note, including a cross-file note. A plain internal link still works as a jump with Back. Missing or ambiguous targets get a short explanation. |
| Images and figures | Show `[Image: …]` with alt text and a caption when present, or `[Image]`. Treat SVG and MathML as text labels with available alternatives. Skip bitmap decoding and publication fonts. A chapter consisting only of images is marked as such. |
| Tables | Present caption then rows as labelled fields, using header associations where available and column order otherwise. Apply column and row spans to preserve header meaning within the table budget. For complex tables, show “Table shown as text” and preserve textual row and cell order. |
| Scripts and direction | Wrap on grapheme boundaries using the same `unicode-width` policy as the Unifont renderer, with two cells for wide Hanzi and breaks between CJK graphemes at sensible punctuation boundaries. Compose supported accents and use a replacement glyph for unavailable characters. Use paragraph-level Unicode bidi and per-line visual order for declared `dir` or first-strong direction, keeping digits, punctuation and Latin runs in context. Keep logical text for search, quote and anchors. Hebrew and mixed lines are a target. Arabic joining, complex Indic shaping, emoji sequences and vertical layouts are limited by the cell renderer. Use horizontal text and tell the writer when the original layout or shaping cannot be reproduced. On consoles, qualify the actual font and directional behavior so reordering happens once. |

Cap reading measure at 76 cells when there is room. At narrower widths the text fills the
available measure. Reflow on resize around the first visible logical position, with wide glyphs
and graphemes kept intact. The footer reports a chapter or section location. Its live screen
count, if shown, is labelled **Screen** and is purely for navigation. Contents, search,
bookmarks and note panels fit the same reader surface.

### Place, bookmarks and search

Save the first visible logical position when the reader settles, leaves a book or exits normally.
Keep one last place per media hash and any named bookmarks, with a default chapter and excerpt
label. A bookmark can be renamed or removed from its list. Save an anchor as media hash,
normalized spine href, EPUB CFI for the start text position where representable, a versioned
logical grapheme offset and a small exact text excerpt with surrounding context. Build CFI
steps from original package and XHTML source structure, using UTF-16 character offsets as
required by CFI. A span later adds an end point for highlights. Bookmarks go to a point.

Verify the direct anchor against its text. If the text projection changes, accept a recovery
match only when quote and context uniquely agree in the same item. If a bookmark can't be
resolved, keep it and offer Contents and manual repositioning. If the last place can't be
resolved, open the saved chapter start when possible and show a brief notice. A new file hash
starts independently. Later Library work can offer migration with review.

Store a versioned JSON record per hash under the existing Grimoire local data directory
(`~/.local/share/grimoire/reader/` by default), with atomic replacement. Cap bookmarks at
128 per file and labels at 120 graphemes. Reader records are device-local in rc36. Commonplace
media backup already works, while these positions and bookmarks stay with this installation.
Use the same anchor model if Library later adopts them.

**Find in book…** scans eligible spine items on demand in a single background job. Search
NFC-normalized text, ignoring case through Unicode lowercase and collapsing display
whitespace. Keep accents significant and map hits back to the exact logical range, including
matches across styled runs and lines. A query stays in this book. Show chapter and excerpt
as results arrive. Enter jumps, `n` or `Shift-N` steps through hits, and Esc cancels a scan
in progress. Carry at most 200 hits and show “First 200 matches. Narrow your search.”
Mark partial results if a section was unreadable or the scan hit the decompression budget.
A newer query, book close or project switch cancels old work and invalidates its results.
Ordinary text navigation remains available while the job runs.

### Quote into a draft and cite it

1. The writer leaves the insertion cursor in an editable Write document. With no valid target,
   **Quote into draft…** asks the writer to put the cursor in Write first and keeps the
   selected text. The target is the last explicitly focused Write editor, identified by
   project, document path, editor slot, cursor and revision. In paired mode a confirm from
   the reader takes focus to that target for the checked edit. A preview naming the project
   and document works in a single window as well.
2. Select contiguous text within one spine item, up to 4 KiB of UTF-8, and press `q`.
   Preview the exact words in logical order and the edition's existing CSL-JSON source.
   Strip display-only wrapping and generated note badges. Preserve meaningful breaks and
   semantic emphasis through trusted Markdown formatting. Escape literal Markdown, including
   apparent citation markers. In the preview, choose inline quotation marks or a block quote.
   Validate both forms through the existing essay export, including placement of the
   citation relative to punctuation.
3. Offer a page or range when a publisher `page-list`, NCX page list or explicit
   `pagebreak` identifies stable printed labels for the whole selection and those fit the
   existing locator grammar. Label the suggestion **Printed page** and let the writer change
   or clear it. An unpaginated book defaults to no locator, `[@key]`. A writer can name a
   chapter or section in their own sentence. Screen numbers, progress and CFI remain
   navigation data. Keep the existing “author named in my sentence” option.
4. Reuse the `@` source workflow's edition provenance, source-key collision rules, disk
   snapshot and document-claim checks. Show the source preview before adding a record or
   accepting changed details. On confirm, revalidate the target, selected book and edition,
   project source snapshot and cursor before writing. Persist the accepted record in
   `sources.json` before inserting the quote plus marker as one editor Undo step. On source
   save failure, keep the draft untouched. If the source was saved and the draft save
   fails, keep the edit in the editor and use the usual save/recovery path. A crash between
   the two saves can leave an unused, valid source record. Undo removes the inserted text
   and citation while retaining the accepted source for reuse. Export uses the existing
   MLA 9 formatter, for example `[@rao2023, p. 42]` in the draft and `(Rao 42)` in the paper.

### Files WrOS can safely read

Apply the same limits on add and open. Reject encrypted ZIP entries and DRM affecting
publication content. Inspect `META-INF/encryption.xml` and recognized rights metadata without
loading protected resources. Accept the standard IDPF and Adobe font-obfuscation declarations
only for declared font resources, which the reader ignores. Refuse unknown encryption on
any resource. If the writer selects a DRM download ticket, explain that WrOS needs an actual
EPUB. The message for protected content is “This book is protected by DRM. WrOS can open a
DRM-free EPUB.” A damaged archive and a file exceeding a limit each get their own message.

| Limit | Initial release value |
|---|---|
| Local EPUB and Drive transfer | 128 MiB of archive bytes, enforced on the stream as well as the advertised size. One staged import at a time. |
| ZIP directory | 8,192 entries, 4 MiB directory, 512 UTF-8 bytes per normalized path. Bound the central directory before letting the ZIP library allocate its index. Refuse split archives and ZIP64 in this size range. |
| Package and text files | 512 KiB each for container, OPF, navigation, NCX and rights documents. 2 MiB per decompressed XHTML item, 2,048 spine items. Cap the sum of declared uncompressed archive entries at 512 MiB and all actual decoded bytes per full-book scan at 64 MiB. Enforce actual output limits and check CRCs when consuming an entry. |
| XHTML and output | 64 nesting levels, 64 attributes per element, 100,000 XML events and 4 MiB of normalized text and run data per item. Cap links and identifiers at 8,192 combined, a table at 1,024 cells, and open note history at 16 jumps. |
| Search and quoting | 128 graphemes per search query, 200 in-memory hits, 4 KiB per quoted passage. |

Use ZIP lookup inside the already-open archive and avoid extracting members to disk. Permit
stored and Deflate entries. Reject traversal, absolute names, control characters, symlink
entries, duplicate normalized names, inconsistent headers and out-of-file offsets. Resolve
relative book links with one URI decode and a single EPUB-root check. File, network, data and
other external schemes cannot open. Discard scripts, event handlers, active SVG, frames,
forms, embedded objects, style sheets and font/media loads. XML entity processing is limited
to predefined and numeric XML references. An inert EPUB 2 DOCTYPE may be recognized and
discarded, with no internal subset or entity declarations. Support UTF-8 and BOM-marked
UTF-16. Filter terminal control characters, bidi overrides in untrusted labels, and unsafe
markup before display or quote serialization. Book text never reaches shell arguments, IPC
selectors or terminal control sequences.

Reject an invalid container, package or unreadable spine at open. If a later chapter is
corrupt, exceeds its limit or uses unsupported encoding, render a named error at its place
and keep the route to next chapter and Contents. If all spine items are unusable, offer to
return to read. Parser work runs on a bounded user-session worker, with cancellation at
buffer and event boundaries. Use checked counters and fallible allocation, with no partial
attach or permanent extracted data from a failed job.

### HP Stream budget

The target is the owner's Gemini Lake laptop with 4 GB RAM and 32 GB eMMC. For one open
book, retain the current chapter and at most one adjacent parsed chapter, subject to a
16 MiB byte budget for reader model, layout, index and search results. Prioritize a
requested chapter over prefetch and pause scanning while the reader needs it. One parsing
worker handles the foreground chapter and cancellable background scans, streaming with
small buffers and yielding at chunk boundaries. No source XML trees, decoded images,
whole-book text index or persistent render cache. Bound transient parser and search
allocations to a further 16 MiB and discard them after each job. Give a chapter parse
5 seconds of wall time and a full search 30 seconds, with partial results labelled if the
scan reaches its deadline.

Each Wayland surface has its own raster and two SHM buffers. At 1366 × 768 the two visible
halves together need about 11 MiB for one RGB raster and two XRGB buffers per pixel across
both halves, before cell buffers, scale, compositor copies or retired buffers during resize.
Measure the actual peak during repeated split, resize and focus-mode transitions. Propose
at most 64 MiB incremental combined Grimoire and sway peak PSS over Write alone at native
scale, with per-process RSS recorded alongside it. Cap or coalesce outstanding
buffer pools on resize. Confirm idle CPU remains within the existing Wayland session
check's budget.

Targets on the laptop, with Wi-Fi off and a 10 MiB mixed-script novel already copied
locally, are p95 under 1 s to the first cold chapter, 200 ms for a warm chapter turn,
50 ms for a key-to-frame while another pane is open, 2 s to the first matching chapter
of a representative query, and under 1 s for cancellation to settle. Measure cold and
warm launches, power on battery, repeated resizes and scans while typing. Also time a
large permitted file and a refused one. Record fixture hashes, p50/p95 over 20 trials,
disk bytes and peak memory. These are targets for qualification.

### Crates and licences

Start with the checkout's highest compatible versions below. They are available in the
locked graph for the Nix build. At implementation verify the newest semver-compatible
WrOS-only versions against the approved registry and pinned Nix Rust toolchain, preserve
the versions Grimoire already locks and the deliberate pins in [Upstream](../../UPSTREAM.md),
and regenerate or verify the shipped notices. The current lock and bundled licence texts
are the offline evidence for this proposal.

| Crate or component | Version and licence | Why |
|---|---|---|
| `zip`, `flate2` | `zip` 8.6.0, MIT. Use its existing Rust Deflate backend, `flate2` 1.1.10, MIT or Apache-2.0. | Reuse the archive and streaming decompression stack. Retain independent application limits and path validation. |
| `quick-xml` | 0.41.0, MIT, already transitive. Promote this version for the reader. | Pull events for container, OPF, navigation and XHTML so caps apply before building text. The existing Word import's `roxmltree` stays on its tree-based path. |
| `unicode-bidi` | 0.3.18, MIT or Apache-2.0, already transitive. Promote for the reader. | Resolve bidirectional paragraphs and line levels before display. The reader maps those runs back to logical graphemes and tests punctuation mirroring. |
| `unicode-width`, `unicode-segmentation`, `unicode-normalization` | 0.2.2, 1.13.3 and 0.1.25, MIT or Apache-2.0. | Existing cell-width, grapheme and NFC rules. Keep the current renderer's width policy and reflow from the original text. |
| `sha2`, `tempfile`, `serde`, `serde_json` | 0.10.9, 3.27.0, 1.0.229 and 1.0.151, MIT or Apache-2.0. | Reuse Commonplace's content identity, atomic files and small versioned JSON records. Use bounded Serde JSON for local sway replies. |
| `ratatui`, `wros-graphics`, `wros-wayland` | Ratatui 0.30.2 and existing WrOS crates, MIT. Embedded Unifont under OFL-1.1. | Preserve the cell renderer, XKB input and per-window Wayland buffers already shipped. Use the standard library for the small sway IPC client. |
| `hayagriva` and the bundled MLA 9 style | Existing Hayagriva 0.9.1 pin, MIT or Apache-2.0. Existing style and locale notices. | Quote insertion generates ordinary project markers and uses the existing MLA exporter. |

An EPUB wrapper or browser engine would need its own limits, entity and resource policy and
licence review. The existing ZIP stack and direct reading of the small set of EPUB structures
keep those controls in WrOS. No new crate family or bundled runtime is proposed.

### One desk with a companion

On native Wayland under WrOS sway, Write is on the left and one companion on the right at
50:50. **Read beside Write** opens the current book or the existing read picker. **Outline
beside Write** opens the project-tagged Outline location used by the existing inline
project-notes panel. **Study beside Write** opens the current filtered
Study queue. Each has the same actions as its solo view, including notes and grades.
Write temporarily hides its internal outline and status panels if its tile is narrow,
leaving its saved Write layout slots intact. Switching the companion keeps the
draft, book position, Outline and Study state. A dirty prompt requires the existing save or
cancel path before an action that would discard it. Pairing is ready at a combined
120×35. If either tile would be below 50×20 cells, show a single view and explain how to
switch. Reapply a temporarily suspended split when space returns, once the topology is
stable.

Persist version, the requested pair (single, Read, Outline or Study) and the last book hash for
the Read companion per project. Use the user-local Grimoire data directory and project ID,
with a canonical path fallback for local projects without a sync ID. A saved copy
can choose its own layout. Save on a successful explicit choice, atomically. Restore after the
project's first frame and after a completed switch. `Close side-by-side` records a single
view and returns to Write. Temporary focus mode, narrow output or unsupported sessions
leave the saved request available. Returning to Write, or to the remembered companion via
its view shortcut, restores a temporarily suspended pair. A missing book opens the read
picker with an explanation.

Implementation follows the [shared Wayland presenter design](2026-11-28-rc34-plymouth-wayland-design.md#one-shared-wayland-presenter).
The current Grimoire backend drops the window ID when converting events and treats a close
as an app close. Keep target `WindowId` through dispatch. Give each window its own Ratatui
terminal state, viewport, hit boxes, redraw tracking and pixel/SHM state. A single `App`,
Commonplace store, project model, editor/save loop and event tick own edits in both views.
Sway keyboard focus and the event's window ID determine where typing, repeat, paste, scroll,
Help and Undo go. Keep at most one modal prompt and draw it in its owning window. Focus
changes preserve it, with the other window refusing conflicting edits until the prompt
resolves. A background frame cannot change the active input target. Primary-window readiness
still follows its first committed frame.

Use the existing `wros.grimoire` primary app ID and a validated role ID
(`wros.grimoire.reader`, `wros.grimoire.outline` or `wros.grimoire.study`). Connect to the
user's `SWAYSOCK` with bounded, framed local IPC. Use `GET_TREE` and known window
events to find the current process's unique windows and get their numeric container IDs.
Wait for the new surface to be mapped and configured. Then turn off the primary's existing
fullscreen state, arrange the two siblings in a horizontal split on the primary's output
and set the desired focus. Use a small set of fixed commands targeted at verified container
IDs, inspect command replies, and verify observed layout and focus in the tree. Run socket
work off the render loop, with a 1 s per-transaction deadline and a 2 MiB reply cap. Leave
other sway windows and outputs alone. If the compositor disconnects, refuses, returns an
unexpected tree, or fails to tile within bounds, close the extra surface if present, restore
solo usability and show “Side-by-side is unavailable. Switch views to keep working.”
Closing the companion uses the same view action. A primary or Wayland connection close
follows the current app shutdown path.

`Ctrl-D` in a pair applies fullscreen to the focused toplevel via sway and hides its normal
chrome as appropriate to that view. The other surface remains mapped behind it with drawing
paused. Leaving focus mode restores the pair and keyboard focus. On the console, Foot and
other sessions without native sway pairing, `Ctrl-D` keeps Write's in-app focus mode.
The reader and Study open as single views and remember their place when the writer switches
back. Keep the existing inline project-notes panel for **Outline beside Write** in these
sessions, where the writing view has room. A one-time message explains why a second window
is unavailable. One Grimoire process owns all the views.

| Context | Proposed keys and actions |
|---|---|
| Everywhere | Keep `F1` for contextual Help, `F10` for the menu, Super tap and `Ctrl-K` for Find anything, and `Super+1` through `Super+4` for Write, read, Outline and Study. When a requested view is already in the split, focus its surface. Asking for another view opens it solo until a member of the pair is requested again. The W r O S tiles offer the same behavior. |
| Pairing | View and Find anything use **Read beside Write**, **Outline beside Write**, **Study beside Write**, **Focus other view** and **Close side-by-side**. Use `Super+Right` for the remembered companion (offer the three choices if none is set) and `Super+Left` to return focus to Write. Show the equivalent menu actions when Super is unavailable. Keep Tab for each view's own controls and F11 for the independent editable document. |
| Reading a book | `Up` / `Down`, `Page Up` / `Page Down` scroll. `[` / `]` jump chapters. `t` opens **Contents**, `Ctrl-F` opens **Find in book…**, `b` opens **Bookmarks**, and `Shift-B` opens **Add bookmark…**. `Tab` / `Shift-Tab` move between visible links and `Enter` follows one. Backspace returns to the previous note or jump location. |
| Selection and return | `v` starts a selection at the first visible text position and shows a caret. Arrows place the caret and Shift with an arrow extends the range by grapheme or display line, including across wraps. Start and end positions always mark one logical range. `q` opens **Quote into draft…** when a selection exists. Esc dismisses the current prompt or selection first, then returns from a note or the book to its edition. The same actions are available in the View menu while reading. |

### Help and qualification

When implementing, add a contextual **Read an EPUB** topic for the book, Contents, book
search, notes, bookmarks and quote preview. Add **Side-by-side views** for view choice,
focus mode and console fallback. Wire both to `help_context`. List each shipped menu row
in `27-the-menu.md`, pressable keys in `24-every-key.md`, exact Find anything action names
in their topics, and cover related changes in `04-focus-mode.md`, `09-a-scene-beside.md`,
`18-compile.md`, `19-paperback-and-epub.md`, `22-on-disk.md`, `26-your-projects.md` and
`28-wros.md`. Check the tutorial, printable keyboard reference, change log, README,
API/network, backup, update and hardware guidance against the implementation. Reader
state and layout are additive local files; test **Go back** with an rc36-touched project and
Commonplace store so rc35 can still boot, edit and resolve existing citations. Retain
valid marker syntax and the existing edition and project formats.

| Check | What to prove |
|---|---|
| Rust unit and integration | Synthetic EPUB 2/3 fixtures for NCX/nav, linear spine, metadata, WrOS-exported notes and return links, tables and image alternatives. Also UTF-8/UTF-16, RTL with embedded Latin and digits, wide CJK, combining marks, zero/missing glyphs, stable anchors across resize and parser changes, duplicate or missing anchors, reopen/dedup/cancel, mocked Drive and USB interruption, and book-wide bounded search and cancellation. Assert literal quote escaping, accepted CSL source, real printed page and unpaginated markers, stale editor/cursor/source refusal, single Undo and existing MLA 9 rendered output. |
| Refusal and failure tests | DRM and obfuscated fonts, malformed ZIP/XML, truncation, CRC failure, duplicate normalized and traversal names, hostile control text, link schemes and scripts, deep XML, oversize entries and aggregate expansion, broken chapter recovery, low disk, interrupted import and cap checks at both sides of each limit. Fakes for Drive and IPC use local data only. |
| Screen renders | Snapshot the full reader at 80×24 and 120×35, including search/contents, footnote return, bookmark list, refusal, quote preview, RTL and CJK. Render Write plus each companion into separately sized targets at a combined 120×35. At 80×24 verify switching in one view, selection/quote across the switch and the fallback message. Exercise actual key routing and contextual Help. |
| NixOS VM on GitHub | Add `epub-reader` with an offline EPUB attached through read or brought in from a test USB. Use two fixtures with distinct projects. Through real Wayland input open each companion, prove two tiled sibling toplevels with the same Grimoire PID via `swaymsg -t get_tree`, verify reader and draft contents, resize and reflow, type in Write, quote/undo, switch focus, enter and leave fullscreen, close the companion, switch and reopen projects, and verify their different remembered choices. Use OCR or glyph checks plus tree and disk assertions. On the text console open the same EPUB, switch views and confirm the one-view flow. |
| Existing VM coverage | Run `wayland-session` for readiness and idle CPU, `wayland-lock` for lock regression, `import-book` for USB/project import, and `mla-paper` for Word/PDF citation output. In the new VM, lock with the pair visible, verify both are covered and that neither view receives typing while locked, then confirm the pair works on unlock. Keep the new VM and tests offline. |

### Screen sketches

Both sketches cover a 120-column by 35-row desk. The split shows the primary and companion as
separate toplevels. Here the focus is in the reader, and its status explains where the quote
would go. The sample passage is invented.

**Reader alone**

```text
+----------------------------------------------------------------------------------------------------------------------+
|W r O S   File  Edit  View  Project  Tools  Settings  Help   Read / Along the Estuary                                 |
|                                                                                                                      |
|                                  Along the Estuary                                                                   |
|                                  Mira Rao                                                                            |
|                                                                                                                      |
|                                  3   Mud and tide                                                                    |
|                                                                                                                      |
|                                  At low tide the mud kept the prints of every                                        |
|                                  bird that had crossed it in the morning. By                                         |
|                                  noon there would be water over them again.                                          |
|                                                                                                                      |
|                                  We marked the waterline with a length of                                            |
|                                  white cord and waited for the turn. [1]                                             |
|                                                                                                                      |
|                                  [Image: stakes beside the waterline]                                                |
|                                  Figure 4. The west bank at low tide.                                                |
|                                                                                                                      |
|                                  A short walk past the stakes took us to a                                           |
|                                  bank of reeds. The current ran faster there.                                        |
|                                                                                                                      |
|                                  We took the readings in the order of the                                            |
|                                  marks on the cord. The wind eased at dusk.                                          |
|                                                                                                                      |
|                                                                                                                      |
|                                                                                                                      |
|                                                                                                                      |
|                                                                                                                      |
|                                                                                                                      |
|  Chapter 3 of 12   Printed page 42   Bookmark: The waterline                                                         |
|  [1] Field note   Tab to select, Enter to open                                                                       |
|                                                                                                                      |
|  t Contents   Ctrl-F Find in book   b Bookmarks   v Select                                                           |
|  F1 Help      [ Previous chapter   ] Next chapter                                                                    |
+----------------------------------------------------------------------------------------------------------------------+
```

**Reader beside Write**

```text
+----------------------------------------------------------++----------------------------------------------------------+
|W r O S   File  Edit  View  Project  Tools  Settings      ||Read / Along the Estuary                                  |
|Write / Tidal Field Notes                                 ||Mira Rao                                                  |
|                                                          ||                                                          |
|Body                                                      ||3   Mud and tide                                          |
|                                                          ||                                                          |
|The markers make change visible at two scales.            ||At low tide the mud kept the prints of every bird         |
|First, they give a fixed point against which              ||that had crossed it in the morning. By noon there         |
|to measure the advancing tide.                            ||would be water over them again.                           |
|                                                          ||                                                          |
|The field account gives a second example. |               |||We marked the waterline with a length of                 |
|                                                          |||white cord and waited for the turn. [1]                  |
|                                                          ||                                                          |
|                                                          ||[Image: stakes beside the waterline]                      |
|                                                          ||Figure 4. The west bank at low tide.                      |
|                                                          ||                                                          |
|                                                          ||A short walk past the stakes took us to a bank            |
|                                                          ||of reeds. The current ran faster there.                   |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|                                                          ||                                                          |
|Body / Paragraph 2                                        ||Chapter 3 of 12   Printed page 42                         |
|                                                          ||                                                          |
|Saved                                                     ||Selection: 15 words   Quote target: Write / Body          |
|                                                          ||                                                          |
|F1 Help   Ctrl-D Focus   Super+Right Read                 ||t Contents   Ctrl-F Find   q Quote into draft             |
+----------------------------------------------------------++----------------------------------------------------------+
```

The vertical marks before the two selected reader lines stand in for selection colour.
The mark after “example.” shows the saved draft insertion point.

## Questions for the owner

1. **Where should a one-off Drive import start?** I recommend the existing `WrOS` folder.
   Put individual EPUBs there or in its subfolders, then copy them on request. This fits the
   linked account's existing browser and leaves the RC37 drop-folder decision open.
2. **May reading places and bookmarks stay on this laptop for rc36?** I recommend local
   saves with stable anchors. Commonplace already backs up the EPUB files. Library can
   pick up portable bookmarks later without making a replacement copy of the book.
3. **What should the first release do when a book relies on pictures or typesetting?**
   I recommend alt text and captions, labelled tables, and horizontal text with bidi.
   For an image-only or fixed-layout book, show a clear explanation. A book in a script
   you read regularly would be a good laptop fixture for the shaping decision.
4. **Which pairing behavior feels right?** I recommend Write on the left and one 50:50
   companion on the right, remembered per project. Let `Ctrl-D` give the focused side
   the full screen, then restore the pair. On the console, keep the existing inline
   Outline and use single-view switching for reading and Study.
5. **What should happen when a quote has no trustworthy page?** I recommend the existing
   author or title citation with a blank locator and a preview. Use an actual publisher
   page label when available and let the writer confirm it. A chapter named in the
   essay's own sentence can help readers find the passage.
