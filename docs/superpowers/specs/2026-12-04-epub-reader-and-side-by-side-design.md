# EPUB reading and side-by-side views in rc36

## For the owner

Open a book from **read** and keep reading offline. Add an EPUB from this laptop, a USB stick
or the `WrOS` folder in Google Drive. WrOS attaches its copy to an edition and files it under
`~/Documents/Commonplace/Books/Rao_Mira/Along_the_Estuary.epub`, for example. Correct the
edition details to rename the file without losing your place. An identical EPUB is recognised
even if you give it another name. The Drive copy of Commonplace is an encrypted backup.

Books use WrOS's type and colours. Headings, emphasis, verse, lists, quotes, tables and footnotes
keep their structure. On the graphical desk you see pictures in the book. On the text console
you get captions or image descriptions. A fixed page made of one picture fits on screen. For
other fixed pages, WrOS shows the text with a one-line notice about the layout. Jump from
Contents, search the book and save named bookmarks. Your last place and bookmarks stay on
this laptop.

Put any two of Write, read, Outline and Study beside each other or one above the other. Use
the View menu or Find anything to pair them. Swap sides, move the divider with keys or by
dragging, or pick 50:50, 60:40 or 70:30. Each project remembers its arrangement. Focus mode
gives the active view the whole screen and brings the pair back when you leave it. On the text
console you can read and write in turn, with your place kept in both.

To use a passage in an essay, leave the writing cursor where you want it, select the words in the
book and choose **Quote into draft…**. The preview shows the passage, source and the book's
printed page or numbered chapter when available. You can change or clear the locator. The
quote and citation go in together and one Undo removes them. The essay can still export its
MLA 9 citation and Works Cited after the EPUB is gone.

## Design

### Scope and starting point

RC36 takes the EPUB reader, readable Commonplace filing for EPUBs and pairing from
[the roadmap](../../ROADMAP.md) and [#190](https://github.com/j5cfk7qm49-web/WrOS/issues/190).
RC37 takes PDFs with text and the Library and Drive work, including the drop folder, metadata
rules and renaming for other media. RC38 takes the deeper Outline work. The existing **read**,
**Outline** and **Study** views are the entry points now. Retain the Commonplace work, edition
and media identities from the [earlier design](2026-11-22-brain-library-review-design.md#reader-stage-4).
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
  For several EPUBs show a file picker with the filed names and the original names as details.
  With none, offer **Add an EPUB…**. Put the same action in File while in read and in Find anything.
  Keep the existing full-path attachment route (`m`) available in editions and send EPUBs
  through the same filing path.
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
- Use the existing `PagedBrain` library root, normally `~/Documents/Commonplace`. File an
  immutable copy at `Books/<Author>/<Title>.epub` and attach it to the edition as
  `MediaKind::Epub`. The catalogue's existing `Media.sha256` and size identify and verify
  the bytes. Keep the original filename as display text in `Media.name`, applying its existing
  character and length checks. Store the relative filing path in a versioned, WrOS-private
  map keyed by hash in the filing edition's existing bibliography JSON. Preserve it when
  editing the edition and omit it from CSL exports and project source snapshots. Use the path
  for opens and SHA-256 for reading places, bookmarks and deduplication.
- File under the first usable credited author's surname first, then given names, joined by
  underscores, such as `Books/Rao_Mira/Along_the_Estuary.epub`. Prefer the explicit sort name
  accompanying the confirmed author, then structured names as surname followed by given names.
  Keep a literal name as entered if the writer or EPUB supplies one string, cleaned with the
  same rules. When there are several authors, append `_et_al` to the first author
  (`Rao_Mira_et_al`). Keep all names in credit order in the edition. Use `Unknown_author` for
  the folder when there is no usable author. Use the writer's confirmed title with words joined
  by underscores, and `Untitled` as the filename fallback if empty after cleaning.
- Normalize each name to Unicode NFC. Keep letters in other scripts as written (for example
  `村上_春樹`), not romanised. Remove punctuation, control and bidi formatting characters, and
  every character in ``~ ! @ # $ % ^ & * ( ) ` ; < > , : \ / ? " | ' [ ] { } =``, so a period
  appears only before `.epub`. Keep hyphens inside words. Join words with underscores, collapse
  repeated underscores, and trim leading and trailing underscores and dots. Prefix `_` to
  Windows device names such as `CON`, `NUL` and `COM1`, including with an extension or
  superscript device digit. Limit each name (author folder, and title stem plus any collision
  suffix and `.epub`) to at most 80 characters before `.epub` and at most 255 bytes of UTF-8
  in total, cutting on a grapheme boundary and never inside a grapheme, while leaving room for
  any collision suffix and `.epub`. Use `Unknown_author` or `Untitled` if the cleaned or
  truncated name is empty. These rules keep paths portable across filesystems and Drive. The
  full title and author credits remain in the catalogue.
- Treat Unicode case-folded, compatibility-normalized names as collisions, including names
  that differ only by combining forms. Reuse a single equivalent existing author directory
  after checking it is a real directory. Suffix the author folder with a short number when that
  path is ambiguous or occupied by something else. For a colliding book title, try
  `<Title>.epub`, then add the year (`Along_the_Estuary_2019.epub`), then add the edition
  label (`Along_the_Estuary_2019_2nd_ed.epub` or `Along_the_Estuary_2nd_ed.epub`) when
  available, and finally a short number (`Along_the_Estuary_2.epub` or
  `Along_the_Estuary_2019_2.epub`) if that is still taken. Check on-disk neighbours as well as
  the catalogue. Use directory-relative operations on verified directories and atomic
  no-clobber publication as the final guard. Leave unrelated files and symlinks untouched.
- Stage, hash and preflight the exact bytes before attaching them. Keep 512 MiB free on the
  destination filesystem. Reuse the archive validation and the hash and no-clobber primitives
  from `grimoire-brain::library`. If the hash is already attached to this edition, open it.
  If another edition has it, show that edition and let the writer open it or attach a
  reference to the same file. The first filing edition determines the shared path. Correcting
  a different edition changes its own credits only. Legacy EPUBs with only a `files/<sha256>`
  entry open by that path. A confirmed new import of those bytes can file the existing inode
  readably and give it a filing edition. An existing file must pass size and hash verification
  before deduplication succeeds.
- The rc35 Commonplace backup and restore tool inventories `files/<sha256>` and the checked
  store records. Keep a verified hard link to the same immutable inode at `files/<sha256>` for
  newly filed EPUBs, using one physical copy of the bytes. Both directories must be on the
  same filesystem. Keep the old journal, edition, media and backup formats: Go back to rc35
  keeps the attachment list, edition edits, citations and encrypted backups usable. The
  encrypted snapshot carries the catalogue and one copy of the EPUB bytes in its existing
  format. On rc36 open of a restored Commonplace, recreate the readable hard link from the
  verified backup entry, using the saved path if free. If rc35 recreated an edition record
  without the private filing field, recover the path from an existing verified readable file
  or file the verified backup entry again. An occupied path uses the collision rules. The
  encrypted Drive backup is separate from the one-book copy from `drive:WrOS`. If rc35
  changed an edition's filing details, offer to apply them to the readable name on rc36.
- When the writer saves corrected title, author, year or edition details, show the proposed
  path. Use an atomic, same-filesystem, no-replace rename of the readable name, including
  moves between author folders. Keep the edition key, hash and `files/<sha256>` link stable.
  A name that cleans to the current path needs no move. On a filesystem that cannot change
  case atomically in place, keep the current filing and report the conflict before saving.
  Plan all moves for an edition before changing any, and reserve distinct targets. Take the
  Commonplace writer and publication guards through one transaction, without reacquiring the
  journal's publication guard inside it. Persist a bounded intent with old and new paths,
  expected hashes and edition versions before publishing. Sync files and parent directories
  and append the edition change as the catalogue commit point. On failure or restart,
  reconcile the intent under the guards against the durable edition and verified bytes.
  Finish a committed move or roll back an uncommitted move before showing the edition. After
  an interruption, remove only names created by that intent and verified to be unreferenced.
  Stop and report a conflict if an outside change prevents safe recovery. The same discipline
  applies to import, including any new work and edition, so cancel, source change, low disk,
  invalid data or project switch leaves no attachment or orphan from the failed import.
- Verify EPUBs at open, including legacy attachments. If a filed copy is missing or altered,
  offer **Find the EPUB again…**. Offer to restore from a verified compatibility link or let
  the writer locate the original hash. Preserve any unrelated replacement at the old path.
  A different EPUB can be attached separately, with its own reading position.

### From EPUB to terminal cells

Check the EPUB media type and open an EPUB 2 or 3 publication by reading
`META-INF/container.xml`, the OPF manifest and the spine.
Use the EPUB 3 navigation document or EPUB 2 NCX for Contents. Fall back to named headings
and spine order when the navigation is absent or unusable. Start with the linear spine and
make supplemental items available through valid contents or inline links. Detect fixed
layout from the package and spine item flags, including item-level overrides in mixed books.

Build a logical, versioned text stream per spine item with paragraph boundaries, semantic runs
and mappings to XHTML nodes. Layout makes a projection of that stream for the current window,
including grapheme boundaries, display cells and a reverse map for hits and selection.
Use WrOS's fonts, sizes, colours and single reading column. Ignore publisher stylesheets
and layout instructions, including columns and floats. Keep the structure in the source.

| Content | Presentation |
|---|---|
| Paragraphs, headings, lists and quotes | Wrap prose at word opportunities, with paragraph spacing, bold headings on their own lines and indented lists and block quotes. Keep list nesting and ordered-list numbers. Fall back to a grapheme break for long tokens. |
| Poetry and preformatted text | Keep verse line and stanza boundaries from markup, hard breaks and preformatted text. Keep indent levels expressed by nesting or leading whitespace in verse, using bounded cells. If a line wraps, indent the continuation and keep it part of the original line for quotes and search. |
| Emphasis and links | Map semantic strong and emphasis to Ratatui bold and italic. Use the existing Unifont overstrike and italic lean in native pixels. Underline navigable links. Only links resolved into the same EPUB are actionable. |
| Notes | Follow local note targets marked by EPUB semantics or DPUB-ARIA, including WrOS's export. Show a wrapped, scrollable note with its own title. Use the recorded origin to return after a note, including a cross-file note. A plain internal link still works as a jump with Back. Missing or ambiguous targets get a short explanation. |
| Images and figures | On native sway, reserve cells for an image and render its pixels there. Keep captions as live text. On the text console or when a resource fails, show the caption and any distinct alternative text, with `[Image]` if both are missing. Use the available text for MathML. |
| Tables | Present caption then rows as labelled fields, using header associations where available and column order otherwise. Apply column and row spans to preserve header meaning within the table budget. For complex tables, show “Table shown as text” and preserve textual row and cell order. |
| Fixed-layout pages | A single image that supplies the page, including a simple SVG wrapper with one local bitmap and no other content, is shown at its original aspect ratio within the available width and height. A figure caption or alt text stays available. Other fixed-layout pages show readable text in source order with “This page’s original layout is not kept.” If the page yields no text, say so beneath the notice. Keep the spine entry navigable. |
| Scripts and direction | Wrap on grapheme boundaries using the same `unicode-width` policy as the Unifont renderer, with two cells for wide Hanzi and breaks between CJK graphemes at sensible punctuation boundaries. Compose supported accents and use a replacement glyph for unavailable characters. Use paragraph-level Unicode bidi and per-line visual order for declared `dir` or first-strong direction, keeping digits, punctuation and Latin runs in context. Keep logical text for search, quote and anchors. Hebrew and mixed lines are a target. Arabic joining, complex Indic shaping, emoji sequences and vertical layouts are limited by the cell renderer. Use horizontal text and tell the writer when the original layout or shaping cannot be reproduced. On consoles, qualify the actual font and directional behavior so reordering happens once. |

Cap reading measure at 76 cells when there is room. At narrower widths the text fills the
available measure. Reflow on resize around the first visible logical position, with wide glyphs
and graphemes kept intact. The footer reports a chapter or section location. Its live screen
count, if shown, is labelled **Screen** and is purely for navigation. Contents, search,
bookmarks and note panels fit the same reader surface.

### Pictures under sway

The reader emits a figure ID, checked local resource reference, logical anchor and reserved
cell rectangle as part of the reader frame. A figure starts with a text placeholder or a
box from checked declared dimensions. Probe the header when the figure intersects the
viewport. Reserve an aspect-ratio box within the reader pane's usable width, capped to the
body height. A single-picture fixed page fits both dimensions.
Keep pending, success and failure inside the same reserved box after the size is known, so a
late decode leaves the reading anchor stable. Scrolling clips the box at the body edge.
In a text backend, use the text alternative in normal flow and skip image probing and decoding.

Pass each native placement with the `WindowId`, frame and layout generation, destination
cell rectangle, clip and an immutable display-sized bitmap reference to the shared presenter.
The presenter converts cells to pixels using that window's current font metrics and scale.
Repaint cells behind the previous image rectangles from the window's backing cell buffer,
even when Ratatui has no changed cells there. Paint images after cells and before the `wl_shm`
blit, respecting the reader body clip and regions occupied by menus and modal panels. An image completion requests
a fresh frame for its own window. Scroll, resize, view swap, book change, focus mode and
window close retire stale placements and cancel obsolete jobs. Images leave text hit-testing,
selection and copy anchored to the logical text. The image layer is optional for each frame.

Decode only figures intersecting a visible native reader body, one job at a time, with no
image prefetch. Check format signatures, entry size and dimensions before allocating. JPEG,
PNG, GIF first frame and WebP supply a single still image. Use decoder scaling or bounded
scanline downsampling to produce pixels at the current display size, without upscaling.
For a codec that needs source-sized internal state, charge it to the scratch cap. Keep the
display-sized result only. Ignore animation and embedded colour profiles and use an alpha
composite against the pane background. Recompute the requested size after a settled resize.

SVG is optional for rc36. Qualify a small permissively licensed offline rasteriser against
the same memory, time and build budgets before enabling it. Allow only inert local vector
content with bounded nodes and paths and with external resources, fonts, scripts and animation
disabled. Use its text alternative if a suitable rasteriser is unavailable. The one-bitmap
fixed-page wrapper can be recognized in XHTML/SVG parsing without invoking a vector renderer.

Use a killable, unprivileged decode worker, exchanging capped bytes and results with no
network or archive-path access. Ask each job to stop after 500 ms. Ending it can take a little longer. On timeout or cancellation
terminate and reap the worker before starting another. Count actual inflated entry bytes as
well as headers. Check both source and returned dimensions, stride, pixel count and allocation
arithmetic. Put a per-process memory ceiling on the worker as a backstop to its decode budget.
On a corrupt image, an exceeded limit or an unsupported format, keep the caption or alternative
available. Bound the failure list to the model budget and remember recent failures for the
current book session to avoid repeated work on scroll.

### Place, bookmarks and search

Save the first visible logical position when the reader settles, leaves a book or exits normally.
Keep one last place per media hash and any named bookmarks, with a default chapter and excerpt
label. A bookmark can be renamed or removed from its list. Save an anchor as media hash,
normalized spine href, EPUB CFI for the start text position where representable, a versioned
logical grapheme offset and a small exact text excerpt with surrounding context. For a picture
or a fixed page with no text, anchor to its spine item and figure element. Build CFI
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
3. Suggest **Printed page** from the EPUB 3 `page-list` or EPUB 2 NCX `pageList`. Resolve
   the local targets in spine order and use the printed labels covering the quote's first
   and last selected graphemes. Suggest a range when trustworthy labels bound both ends on
   different pages. An isolated `pagebreak` can serve as a target from the page list. If an
   otherwise usable list does not identify the selection, leave the locator blank. With no
   usable page list, suggest **Chapter** only when the publisher explicitly numbers the
   containing chapter in Contents or its heading. Use the supplied number, including Roman
   numerals, and require it to identify the entire selection. With no such number, suggest
   **No locator**. Screen counts, spine indexes, CFI and progress stay navigation data.
   The preview shows the locator type and value. Let the writer choose Printed page, Chapter
   or No locator, and edit or clear the value. Keep the existing “author named in my
   sentence” option.
4. Reuse the `@` source workflow's edition provenance, source-key collision rules, disk
   snapshot and document-claim checks. Show the source preview before adding a record or
   accepting changed details. On confirm, revalidate the target, selected book and edition,
   project source snapshot and cursor before writing. Persist the accepted record in
   `sources.json` before inserting the quote plus marker as one editor Undo step. On source
   save failure, keep the draft untouched. If the source was saved and the draft save
   fails, keep the edit in the editor and use the usual save/recovery path. A crash between
   the two saves can leave an unused, valid source record. Undo removes the inserted text
   and citation while retaining the accepted source for reuse. Export uses the existing
   MLA 9 formatter. Use `[@rao2023, p. 42]` for an ordinary printed page, rendered as
   `(Rao 42)`, and `[@rao2023]` for no locator, rendered as `(Rao)`.
5. Keep chapter locators compatible with rc35's page-only marker grammar. Write an ordinary
   marker followed immediately by a versioned private manuscript note, for example
   `[@rao2023]%%wros-locator v1 ch. 3%%`. Rc36's MLA path reads that note before normal
   note stripping and passes a typed Chapter locator to the formatter for `(Rao, ch. 3)`.
   Use `%%wros-locator v1 page "α′"%%` for a literal printed label outside the old page
   grammar, using the Page locator in MLA. Limit the decoded label or range to 64 UTF-8 bytes.
   Quote it as JSON and encode percent signs as `\u0025` within the note. Validate the exact note
   grammar and adjacency to one locator-free marker in citation-eligible prose. Unrecognized
   notes follow existing handling. Encode literal percent signs in note delimiters as Markdown
   character references so quote text survives note stripping and exports as written. The
   locator travels in the manuscript with the citation through sync, copies and Undo. Rc35
   strips the note and compiles the ordinary author or title citation with Works Cited.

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
| Pictures | 8 MiB per inflated image entry, 8,192 pixels per source edge and 8 million source pixels (3.5 million for GIF and WebP, whose decoders keep a second full-frame buffer; larger ones are refused before decoding and show their text). Cap the output at 2 million pixels, within the displayed rectangle, with checked four-byte pixel storage. Downsample to fit the output cap for larger viewports. One job, 32 MiB of scratch including input, 96 MiB of worker address space and asked to stop after 500 ms. |
| Search and quoting | 128 graphemes per search query, 200 in-memory hits, 4 KiB per quoted passage. |

Use ZIP lookup inside the already-open archive and avoid extracting members to disk. Permit
stored and Deflate entries. Reject traversal, absolute names, control characters, symlink
entries, duplicate normalized names, inconsistent headers and out-of-file offsets. Resolve
relative book links with one URI decode and a single EPUB-root check. File, network, data and
other external schemes cannot open. Discard scripts, event handlers, active SVG, frames,
forms, embedded objects, style sheets and font/audio/video loads. XML entity processing is limited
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
small buffers and yielding at chunk boundaries. Retain the logical model and the visible
image cache in memory. Avoid source XML trees and a whole-book text index. Bound transient
parser and search allocations to a further 16 MiB and discard them after each job. Give a chapter parse
5 seconds of wall time and a full search 30 seconds, with partial results labelled if the
scan reaches its deadline. Give display-sized bitmaps an 8 MiB process-wide LRU, including
all bitmaps held by live frames. Pin visible images for the current frame and evict older
entries first. Key by book hash, resource and output pixel size. Release book entries on
close. Keep excess figures in text form until room is available. Cache entries that have
scrolled away may be reused at the same size. Allow only one queued visible decode in
addition to the running job. Keep neither images nor a render cache on disk.

Each Wayland surface has its own raster and two SHM buffers. At 1366 × 768 the two visible
halves together need about 11 MiB for one RGB raster and two XRGB buffers per pixel across
both halves, before cell buffers, scale, compositor copies or retired buffers during resize.
Measure the actual peak during repeated split, resize and focus-mode transitions. Propose
at most 64 MiB incremental combined Grimoire and sway peak PSS over Write alone at native
scale, with per-process RSS recorded alongside it. Cap or coalesce outstanding
buffer pools on resize. Aim for at most 96 MiB incremental combined PSS, including the
worker, while decoding visible pictures. Confirm idle CPU remains within the existing
Wayland session check's budget. Measure turning illustrated pages, resize and cancelling a
decode while typing on the other side.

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
| Bitmap decoders | `image` 0.25.10 is already locked with PNG. Qualify only the JPEG, PNG, GIF and WebP codec paths against the offline build, licences and decode limits. | Preserve the pinned `image` version. Check codec features and any added decoder dependencies and notices when implementing. Require display-sized output within the worker limits for all four formats. |
| `hayagriva` and the bundled MLA 9 style | Existing Hayagriva 0.9.1 pin, MIT or Apache-2.0. Existing style and locale notices. | Quote insertion generates ordinary project markers and uses the existing MLA exporter. |

An EPUB wrapper or browser engine would need its own limits, entity and resource policy and
licence review. The existing ZIP stack and direct reading of the small set of EPUB structures
keep those controls in WrOS. No SVG rasteriser is identified in the locked graph.

### One desk with a companion

On native Wayland under WrOS sway, place any two distinct views from Write, read, Outline
and Study in a pair. Choose a **Pair with…** action from the current view to open the other
view. The first pairing starts left-right at 50:50, with the current view on the left.
For an existing pair, a third view replaces the other slot when explicitly paired. Read
opens the current book or picker. Outline opens the project's notes on first pairing from
that project and then keeps its position. Study opens its current filtered queue. Each view
keeps its solo actions. Write temporarily hides its internal outline and status panels in a
small tile, leaving its layout slots intact. Switching views preserves the draft, book place,
Outline and Study state. A dirty prompt follows the existing save or cancel path.

Use compact pane chrome down to 34×10 cells per tile, including the divider grip. The presets
give 50, 60 or 70 percent to the left or top slot. Arrow keys move the divider in steps of
five percentage points. A drag moves it continuously. Clamp the divider to the two minimum
sizes. If a saved ratio needs clamping, keep the requested ratio and restore it when there
is room. At a combined 120×35, support all three presets in either orientation. When both
minimums cannot fit, show one view with a way to switch and resume the pair when space returns.

Persist a versioned, ordered pair, orientation, requested ratio, last focus and the last book
hash for read per project. Use the user-local Grimoire data directory and project ID, with a
canonical path fallback for projects without a sync ID. A saved copy can choose its own layout.
Atomically save after verified commands and on a successful drag release. Restore after the
project's first frame and after switching projects. **Swap sides** exchanges view assignments
and keeps focus on the same view, now in its new slot. **Close side-by-side** clears the saved
pair and leaves the active view open. Focus mode, temporary solo views, small outputs and
unsupported sessions leave the saved pair available. Request either of its views to restore
it when possible. A missing book opens the read picker with an explanation.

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

Use `wros.grimoire` for the primary surface and `wros.grimoire.companion` for the other.
The IDs belong to slots and remain stable when view assignments change. Connect to the
user's `SWAYSOCK` with bounded, framed local IPC. Use `GET_TREE` and known window
events to find the current process's unique windows and get their numeric container IDs.
Wait for the new surface to be mapped and configured. Then turn off the primary's existing
fullscreen state, arrange the two siblings in a left-right or top-bottom split on the primary's
output and set the desired focus. Use a small set of fixed layout, resize and focus commands
targeted at verified container IDs. Inspect command replies, tree rectangles and focus. Run socket
work off the render loop, with a 1 s per-transaction deadline and a 2 MiB reply cap. Leave
other sway windows and outputs alone. If the compositor disconnects, refuses, returns an
unexpected tree, or fails to tile within bounds, close the extra surface if present, restore
solo usability and show “Side-by-side is unavailable. Switch views to keep working.”
Closing the companion uses the same view action. A primary or Wayland connection close
follows the current app shutdown path.

In the first slot draw a grip one cell wide or high at the shared edge. Take pointer motion
only after a primary-button press on this hit area. Use the Wayland implicit grab to track
pixel movement through release, including over the other tile, from the first slot's fixed
outer origin. Clamp the requested size, coalesce updates to one in-flight resize, and check
the final tile sizes before saving. Escape, a lost grab or a changed topology cancels the
drag and restores the last confirmed ratio where possible. Handle the grip inside the
Grimoire surface.

`Ctrl-D` in a pair applies fullscreen to the focused toplevel via sway and hides its normal
chrome as appropriate to that view. The other surface remains mapped behind it with drawing
paused. Leaving focus mode restores the orientation, ratio and keyboard focus. On the
console, Foot and other sessions without native sway pairing, `Ctrl-D` keeps Write's in-app
focus mode.
The reader and Study open as single views and remember their place when the writer switches
back. Keep the existing inline project-notes panel for **Outline beside Write** in these
sessions, where the writing view has room. A one-time message explains why a second window
is unavailable. One Grimoire process owns all the views.

| Context | Proposed keys and actions |
|---|---|
| Everywhere | Keep `F1` for contextual Help, `F10` for the menu, Super tap and `Ctrl-K` for Find anything, and `Super+1` through `Super+4` for Write, read, Outline and Study. Requesting a view in the pair focuses it. Requesting another view opens it solo until the writer requests one from the pair. The W r O S tiles do the same. |
| Choose views | View and Find anything offer **Pair with Write**, **Pair with read**, **Pair with Outline** and **Pair with Study** as applicable. **Focus other view** uses `Ctrl-Alt-Tab`. **Swap sides** uses `Ctrl-Alt-S` in either orientation. **Close side-by-side** leaves the active view open. |
| Arrange the pair | View and Find anything offer **Split left-right**, **Split top-bottom**, **Set split to 50:50**, **Set split to 60:40**, and **Set split to 70:30**. Use `Ctrl-Alt-Left` and `Ctrl-Alt-Right` for a vertical divider or `Ctrl-Alt-Up` and `Ctrl-Alt-Down` for a horizontal divider. The same motions are available via **Move divider left**, **Move divider right**, **Move divider up** and **Move divider down** when applicable. Drag the divider for finer adjustment. |
| Focus mode | `Ctrl-D` and **Toggle focus mode** expand the active view and restore the pair. Keep Tab for each view's own controls and F11 for Write's independent editable document. |
| Reading a book | `Up` / `Down`, `Page Up` / `Page Down` scroll. `[` / `]` jump chapters. `t` opens **Contents**, `Ctrl-F` opens **Find in book…**, `b` opens **Bookmarks**, and `Shift-B` opens **Add bookmark…**. `Tab` / `Shift-Tab` move between visible links and `Enter` follows one. Backspace returns to the previous note or jump location. |
| Selection and return | `v` starts a selection at the first visible text position and shows a caret. Arrows place the caret and Shift with an arrow extends the range by grapheme or display line, including across wraps. Start and end positions always mark one logical range. `q` opens **Quote into draft…** when a selection exists. Esc dismisses the current prompt or selection first, then returns from a note or the book to its edition. The same actions are available in the View menu while reading. |

### Help and qualification

When implementing, add **Read an EPUB** (`40-read-an-epub.md`) for import, edition correction,
Contents, book search, pictures and fixed pages, notes, laptop-local bookmarks and the quote
preview. Add **Side-by-side views** (`41-side-by-side-views.md`) for choosing and swapping
views, divider keys and dragging, presets, orientations, per-project restore, focus mode and
console fallback. Wire both to `help_context`, including their pickers and prompts. List each
shipped menu row in `27-the-menu.md`, pressable keys in `24-every-key.md` and exact Find anything
action names in their topics. Explain filing and encrypted backup in `22-on-disk.md`, and reading
and companion choice alongside projects in `26-your-projects.md`. Check related help in
`04-focus-mode.md`, `09-a-scene-beside.md`, `18-compile.md`, `19-paperback-and-epub.md`,
`20-sync-and-conflicts.md` and `28-wros.md`. Check the tutorial, printable keyboard reference,
changelog, README, API/network, backup, update and hardware guidance when implementing.
The reader's local state and per-project layouts use additive files.

| Check | What to prove |
|---|---|
| Filing and recovery | Check removal of punctuation, control and bidi characters, and every character in ``~ ! @ # $ % ^ & * ( ) ` ; < > , : \ / ? " \| ' [ ] { } =``, keeping hyphens inside words, collapsing repeated underscores, trimming leading and trailing underscores and dots, and leaving a period only before `.epub`. Check 80-character and 255-byte UTF-8 truncation on a grapheme boundary (never inside a grapheme) and suffix budgets. Check `_et_al` for several authors, `Unknown_author` for a missing author, `Untitled` when empty after cleaning, Windows reserved names, and a CJK name kept in Unicode NFC (`村上_春樹`). Check collisions with a year (`Along_the_Estuary_2019.epub`), without a year (edition or short number), NFC and caseless collisions, and a manual file occupying a target. Check atomic rename after correcting a book's details (within the same author folder and across author folders), concurrent duplicate imports, verification before reuse, opening legacy EPUBs and shared references. Inject failure after each publication step, including between rename and catalogue commit, and reopen to verify the winning path, edition, hash, bookmark and unchanged fallback hard link. Verify low disk, cancelled or interrupted local/USB/mock Drive imports, wrong hashes, and successful reattachment. |
| EPUB structure and anchors | Use synthetic EPUB 2/3 fixtures for NCX/nav, mixed spine order, notes and return links, tables, whitespace-sensitive verse, nested lists, book CSS ignored and each fixed-page outcome. Include UTF-8/UTF-16, mixed RTL and Latin/digits, CJK and combining marks. Exercise book-wide search and cancellation, anchor recovery and non-unique anchors, resize and reopen at a text or figure anchor. Assert bookmarks and last place survive a rename and are absent in a fresh device profile after a Commonplace restore. |
| Picture safety and pixels | Use tiny local JPEG, PNG, animated GIF and WebP fixtures with known pixels. Verify the GIF first frame, aspect ratio, clipping, alpha, fixed-page fitting, menus above the image, text fallback, and that a resized or hidden view cannot receive an outdated bitmap. Use an instrumented decoder for offscreen and console zero-decode checks, cache accounting and eviction, job cancellation and timeout/reaping. Exercise malformed headers, huge dimensions, ZIP and codec expansion, oversized output, invalid stride and optional SVG resource or complexity refusal. |
| Other refusal cases | Cover DRM and obfuscated fonts, malformed ZIP/XML, truncation, CRC failure, duplicate normalized and traversal names, hostile control text, link schemes and scripts, deep XML, oversized entries and aggregate expansion, broken chapter recovery and boundary values. Fakes for Drive and IPC use local data only. |
| Quote and MLA 9 | Test EPUB 3 and NCX printed labels, a range, a literal label outside the old page grammar, page-list precedence over a numbered chapter, an uncovered span, numbered chapters with no page list, and an unnumbered book. Include a stray pagebreak, preview edits and clear, MLA output `(Rao 42)`, `(Rao, ch. 3)` and `(Rao)`, and author suppression. Cover literal quote escaping, accepted CSL source, stale target and source refusal, and one Undo for the quote and locator. Export the chapter fixture through rc35 Word/PDF as an ordinary citation with Works Cited and confirm the chapter returns on rc36. |
| Screen renders and keys | Snapshot the reader at 80×24 and 120×35, including Contents, search, note return, bookmarks, quote preview, fixed layouts, picture fallback, RTL and CJK. Render all six distinct pairs in both orders, with compact panes and both orientations. Exercise real key routing, Help, manual versus preset divider sizing, wrong-axis keys, focus mode and narrow-screen suspension and restore. Test typing, selection and quoting across solo view switches. |
| NixOS VM on GitHub | Add `epub-reader` with offline fixtures and two projects. Import a book from a test USB. Verify two tiled sibling toplevels with the same Grimoire PID in `swaymsg -t get_tree`. Exercise key and pointer divider moves, presets, swap, both orientations, focus mode, typing, quote/Undo and per-project restore. Assert tree rectangles and capture pixels for the picture, resized reader and top-bottom pair. Lock with the pair visible, check that both views are covered and typing reaches neither, and resume the pair on unlock. Open the same EPUB on the text console and check the alternative and one-view flow. |
| Existing VM coverage | Run `wayland-session`, `wayland-lock`, `import-book`, `mla-paper`, `brain-backup` and `update-goback`. Qualify rollback from an rc36-touched project and Commonplace with the actual rc35 generation. Verify boot, existing Commonplace and project edits, attachment listing, MLA export, backup and restore of the existing snapshot shape, then return to rc36 and reopen the filed EPUB. Use local encrypted backup fixtures for this check. |

### Screen sketches

The sketches show the same invented passage in the text console and the graphical desk.
In the pair with Write, the reader has focus and its footer names the quote target.

**Reader alone on the text console**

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

**Reader beside Write with a text alternative**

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
|F1 Help   Ctrl-D Focus   Ctrl-Alt-S Swap sides            ||t Contents   Ctrl-F Find   q Quote into draft             |
+----------------------------------------------------------++----------------------------------------------------------+
```

The vertical marks before the two selected reader lines stand in for selection colour.
The mark after “example.” shows the saved draft insertion point.

**Reader on sway with a picture**

The shaded area represents decoded pixels in the figure's reserved cells. The caption is text.

```text
┌──────────────────────────────────────────────────────────────────────┐
│ Read / Along the Estuary                          Chapter 3 of 12    │
│                                                                      │
│ We marked the waterline with a length of white cord and waited       │
│ for the turn. [1]                                                    │
│                                                                      │
│ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░    │
│ ▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒    │
│ ▒▒▒▒▒▒▒▓▓▒▒▒▒▒▒▒▒▒▒▒▒▒▓▓▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▓▓▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒     │
│ ▒▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▒     │
│ ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓     │
│ Figure 4. The west bank at low tide.                                 │
│                                                                      │
│ t Contents   Ctrl-F Find in book   b Bookmarks                       │
└──────────────────────────────────────────────────────────────────────┘
```

**Outline above Study at 60:40**

The grip at the bottom of Outline moves the horizontal divider. Study has focus.

```text
┌──────────────────────────────────────────────────────────────────────┐
│ Outline / Tidal Field Notes                                          │
│                                                                      │
│ › Questions for the next visit                                       │
│   Which stakes stay exposed at low tide?                             │
│   Places to check against the field account                          │
│                                                                      │
│ F1 Help   Ctrl-Alt-S Swap sides                                      │
├───────────────────────────────── ⋯ ──────────────────────────────────┤
│ Study / Tidal Field Notes                                  2 due     │
│                                                                      │
│ What is the purpose of the cord in the field account?                │
│                                                                      │
│ Enter Show answer   Ctrl-D Focus   Ctrl-Alt-Tab Focus other view     │
└──────────────────────────────────────────────────────────────────────┘
```

## Decisions

1. **Filing.** File each import readably under `Books/<Author>/<Title>.epub` in Commonplace
   (for example `Books/Rao_Mira/Along_the_Estuary.epub`), attached to its edition. Join words
   with underscores, keep hyphens inside words, strip punctuation and reserved characters, keep
   non-Latin scripts in Unicode NFC (such as `村上_春樹`), cap each name at 80 characters before
   `.epub` and 255 bytes of UTF-8 on a grapheme boundary, use `_et_al`, `Unknown_author` and
   `Untitled` fallbacks, and resolve
   collisions with year, edition or a short number. Verify and deduplicate by catalogue
   SHA-256. Edition corrections rename the file atomically. Go back to rc35 keeps the existing
   catalogue and backup usable. Drive remains a one-book copy from `WrOS`. The Commonplace copy
   on Drive is an encrypted backup. Rc37 keeps the drop folder, metadata work and renaming for
   other media.
2. **Reading places.** Last place and named bookmarks stay on this laptop in rc36.
3. **Pictures.** Draw visible JPEG, PNG, GIF first frames and WebP at display size under sway,
   with an 8 MiB bitmap cache. Use SVG only if a small permissively licensed rasteriser
   qualifies. The text console uses the caption or text alternative.
4. **Typesetting.** Use WrOS's type and colours. Keep headings, emphasis, lists, block quotes,
   verse breaks and indents, tables and footnotes. Fit a single-picture fixed page to the pane.
   Other fixed pages show text and a one-line notice about the dropped layout.
5. **Pairing.** Any two views can go in either order, left-right or top-bottom. Swap, resize by
   key or drag, or pick 50:50, 60:40 or 70:30. Each project remembers its arrangement. Focus
   mode gives the active view the whole screen.
6. **Quote locators.** Suggest the printed page from the EPUB page list, otherwise an explicit
   chapter number when the book has no usable page list, otherwise no locator. Never compute
   a page or location. The writer reviews and can change or clear it in the preview.
