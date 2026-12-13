# PDF reader and Library

## Decisions for the owner

1. **Where reading starts.** Open PDFs in Original page on the graphical desk
   and Fitted text in the terminal. Remember the writer's choice per PDF on
   this laptop.
2. **How the drop folder works.** Make it an inbox checked from Library, with
   `~/Documents/Library Drop` and `WrOS/Library Drop` on Drive. Confirm each
   import and leave the source file in the inbox.
3. **Permission for catalogue matching.** Prefill from the file on this
   laptop. Offer **Look up details…** in review and show the query before it
   goes online. The existing online-catalogue setting applies.

Approve these defaults before implementation. [Roadmap](../../ROADMAP.md#rc37--pdf-reader-and-library)
· [RC37 decision brief](../../RC-FORWARD-DESIGN-NOTES.md#rc37-decision-brief-reading-and-library)

## What a writer can do

- **Open a PDF.** In Library, choose a work, edition and attachment. A single
  readable attachment opens directly. A mixed edition shows the format and
  filename of each attachment. The PDF opens at the last place on this
  laptop. **Go to page…** lets you choose a one-based file page or an
  explicit PDF page label, and lists the choices when a label occurs twice.
- **Read the original or fit the text.** A paper opens as a page in Sway.
  Zoom in on a diagram or pan with the keyboard or pointer. Switch to
  **Fitted text** to read in a narrow pane beside Write. Switching keeps the
  page and, where there is a matching text position, the current passage.
  A scanned page can be viewed in Sway. The terminal shows its page position
  and an explanation when there is no usable text.
- **Find and copy.** Use the existing reader's **Find in book** action.
  Results show a page and a snippet, and open the same passage in either
  view. Where pages have no usable text, search reports how many it skipped.
  Select text by keyboard or, in the graphical view, by pointer. Copy
  preserves the visible hyphen in a word broken across a source line.
- **Save a highlight or note.** Select words and use **Save highlight to
  Brain**. Use **Add note to Brain…** with a selection or on the current
  page. Review the captured quote, title, author and page details. You can
  edit the displayed details or add your own note. Later, **Open source**
  from the Brain note goes back to the page and shows the saved selection.
  If the file is unavailable, the note and saved quote remain readable.
- **Cite a page.** Use **Quote into draft…** for a selection or **Cite
  this page…** for a citation alone. The preview shows the draft target,
  edition and file page. It suggests an explicit source page label when
  available. On an unlabelled PDF, the writer can enter a printed page or
  leave the locator blank. Saving the preview is one undoable writing edit.
- **Review a drop.** Put a PDF in the laptop or Drive drop folder and choose
  **Review drops…** from Library. Open a row to check its source and
  proposed details. A file titled `scan0004.pdf` may have only a filename
  suggestion. Request a catalogue lookup if useful, choose any suggested
  fields, then confirm where it should be filed. The source stays available.
- **Correct details and rename.** Change an edition's title or author and
  review the resulting readable filename before saving. For example,
  `Books/Unknown_author/scan0004.pdf` can become
  `Books/Rao_Mira/Along_the_Estuary.pdf`. Existing Brain links, reading
  places and bookmarks still open the same bytes and page.

## The six questions

| Question | Recommendation | Alternative and trade-off |
|---|---|---|
| 1. Page view or fitted text by default? | Offer both. Start in Original page, fit to pane, in Sway. Start in Fitted text on the console and in Foot. Store the graphical preference with the PDF reading state. A terminal visit leaves that preference available next time in Sway. | Fitted text everywhere is easier to implement but obscures the original layout on figures, facing pages and ambiguous columns. Showing both at once competes with the writing pane and leaves little room on the HP Stream. |
| 2. Where do marks go? | Save notes and highlights as ordinary Brain items with a source reference. Draw saved marks in the reader from Brain. Preserve original PDF bytes and keep page extraction replaceable. | Writing PDF annotations could make marks visible in other readers, but changes the fingerprint and creates two editable copies of the same note. |
| 3. What is local and what syncs? | Keep last place and named bookmarks on this laptop, as with EPUB. Save notes and highlights in Commonplace and include them in its existing encrypted backup. Live Brain sync belongs to RC39. | Syncing reading state or annotations through Drive now makes concurrent editing, deletion and missing-media behavior part of this sprint. The existing backup provides recovery without a second writer. |
| 4. When do drops get checked and accepted? | Scan on **Review drops…** or **Refresh**, and list a bounded batch. Stage only the selected file. Require per-file confirmation. For an exact duplicate, open the existing copy or explicitly attach a reference. For different bytes with the same name, show a safe suffix before saving. | A watcher with automatic filing would catch drops sooner, but can see half-written files and silently accept wrong metadata or the wrong edition. A source move would also remove the writer's original. |
| 5. Which metadata governs filing? | The writer's confirmed edition record is authoritative for credits and naming. Show field provenance in import review. Preview a readable rename, then commit it with the edition correction. References use stable IDs and SHA-256. | Embedded metadata and catalogue ranks are convenient defaults but can describe an export, another edition or a bad guess. Using a filename or catalogue ID as the reference would break links on correction. |
| 6. What happens offline or when Drive disagrees? | Keep an independent local copy after confirmation. Treat Drive as a read-only inbox. Pause or retry failed transfers, flag changed or ambiguous remote entries, and review different bytes as a separate import. Keep notes visible when media is missing. | Mirroring the inbox against Commonplace would propagate remote renames, deletions and conflicts to active reading. It needs the sync and recovery design from RC39. |

## Library review, filing and recovery

**One path into Commonplace.** Reuse the EPUB import picker for **This
laptop**, **USB stick**, and the existing deliberate Drive copy from
`drive:WrOS`. The drop-folder view is another entry to the same review
flow. Scan only direct children of the two inboxes, with bounded pages and a
refresh. Leave missing, unreadable and ambiguous rows visible with a reason.
Show confirmed entries as **Already in Library** when their recorded source
version still matches. Such a receipt helps the list only. Deduplication
still verifies the staged bytes. Keep the existing EPUB review and filing
rules. Send supported audio attachments through the same Library review and
rename flow, using the existing audio formats and playback behavior. Use
`Books/<Author>/<Title>.pdf` for PDFs and
`Audio/<Author>/<Title>.<extension>` for audio. The attachment row keeps the
original filename. [EPUB import and filing](2026-12-04-epub-reader-and-side-by-side-design.md#get-a-book-and-keep-it-offline)

**Review what the file says.** Stage and hash the exact bytes before review.
Check file type and limits. A genuinely image-only PDF can be filed with a
clear status. A password-protected or damaged PDF can be kept as an
attachment after an explicit **Keep file** confirmation when the staged
bytes passed file-type and size checks. Show the reason reading is blocked.
Reject a wrong file type, unsafe path, changed source during staging or
exceeded limit. For a new edition show editable type, title, author or
creator, issued date, publisher or container, edition and any DOI or ISBN.
Read PDF Info and supported XMP fields from the staged file, with their
source shown and disagreements visible. A PDF creation date describes the
file. Publication date stays blank without publication evidence. A
filename supplies a low-confidence title when useful. Audio can start from
the filename and writer-entered details. Empty fields can stay empty where
the existing edition schema permits.

**Review what catalogues suggest.** Reuse `catalogue::Search`, DOI/ISBN
classification, edition picking, name resolution and the existing fetch
seam. Explicit lookup offers a validated DOI to Crossref or ISBN to Open
Library first, then an editable title/author query if needed. A matching
identifier may prefill untouched blanks, with provenance. A conflicting
identifier, multiple hits or title-only match shows candidates and their
differences for the writer to choose. Preserve typed fields and never
commit an edition or change destination on a reply. An existing edition
keeps its credits unless the writer explicitly edits them. Discard
replies to a closed review, old query or changed attachment. With lookup
off, unavailable or empty, the prefilled local form still works. Display
the fields to be sent and the provider. File bytes, local paths, hashes,
notes and selections stay local. The Library of Congress is consulted
through the existing author authority path after selection, alongside
Open Library and Wikidata. [Catalogue network use](../../API_AND_NETWORK_USE.md#catalogue-lookups)

**Keep copies and names safe.** Reuse the EPUB transaction, with its
portable name cleanup, collision rules, in-library staging, verified
directory operations, no-clobber publish and recovery intent. Preserve
the existing EPUB private catalogue field and its behavior. Other formats
can use a sibling versioned filing field, omitted from exported
bibliographies and project source snapshots. The first filing edition
controls a shared readable filename. Verify and retain the compatibility
hard link at `files/<sha256>` on the same filesystem so there is one
physical copy and the existing backup still inventories it. Legacy
attachments open by hash. Offer readable filing for a legacy attachment
on a confirmed correction or reimport. Keep 512 MiB free during staging,
including transient copies. Check both the catalogue and on-disk names
for collisions. If a target changes after preview, return to review.
Crash recovery follows the durable edition under the existing publication
guard. Finish a committed move or reverse the uncommitted names after
verifying their ownership. An interrupted import never consumes a drop.

**Treat Drive as a source.** Reuse the linked account and the EPUB
listing/download service pattern under `WrOS`. Pin the selected Drive item
and available revision/size/checksum, with verified exact-name resolution
when an ID is unavailable. Treat duplicate names as ambiguous when they
cannot be distinguished. Check the source before and after transfer and
discard a partial or changed transfer. Report the conflict and offer to
refresh and review again. A remote rename, replacement, deletion or offline
session leaves confirmed local files and notes available. To recover a
missing local file, try the verified compatibility link or ask the writer
to locate or explicitly fetch the original. Accept the recovery only on an
exact hash match. Different bytes can be kept as another attachment. An
encrypted Commonplace backup stays separate from the Drive drop folder.

## Reading, search and citations

Use the current Read view, its Library entry points and the EPUB reader's
interaction patterns for scrolling, selection, search, bookmarks, help
and quote previews. Keep PDF page state in a separate module and the
current EPUB chapter model in place. In Sway, use the existing Wayland
bitmap layer and clipping for the PDF viewport, then draw marks and
overlays through the reader. Use the same app-owned Read view beside
Write, including focus, swap and resize. The text console and Foot use
Fitted text with explicit page boundaries. At 80×24, full-width focus
mode keeps the operations available. Keyboard access covers page jump,
zoom and pan where Original page is available. Preserve focus and release
stale tiles across resize, view switch and surface retirement. Follow
the existing lock and session lifecycle.

Build a bounded, versioned per-page character layer from
`page.text()?.chars()`, with source character offsets and boxes in
unrotated PDF coordinates. Filter out-of-crop and control content and
track generated separators. Keep fitted reading order as a separate
projection with a map back to the character layer. Prefer trustworthy
structure or separable text blocks, then use stable extraction order
with a layout notice where order is uncertain. Preserve paragraph and
page breaks where supported. Tables, figures, columns and vertical
writing can lose spatial structure in fitted text. Where a page has
unreliable text or unresolved reading order, say so, offer Original
page where available and retain page-level note and citation actions.
Distinguish an apparent image-only page, a blank page and a failed
extraction where the available evidence permits. Use **No usable text
on this page** where it cannot. OCR belongs to RC40.

**Line-end hyphens.** PDFium reports U+0002 for both a discretionary
break in `interna- / tionalization` and a real hyphen in `well- / known`.
Keep the marker, glyph box and source-line boundary in the character layer.
In fitted text, default copy and the proposed quote, render the marker as
a visible hyphen and join the source lines within the word. The quote
preview lets the writer remove a publication's discretionary hyphen.
Search accepts both spellings at marked boundaries, so
`internationalization` and `interna-tionalization` reach the same hit,
and `well-known` and `wellknown` do too. Deduplicate by original source
span. Use a bounded match over optional markers rather than generating
all spellings. Ordinary mid-line hyphens stay literal. Preserve the map
from both forms to the same glyphs, and keep the original selection when
the writer edits the displayed quote. [Research and fixtures](2026-11-22-pdf-reader-ocr-research.md#implementation-rules-for-rc37)

Search page-by-page over the same mapped text, with the current page
first and the remaining pages scanned in order. Show partial results as
they arrive and label cancellation and time limits. Keep reading and
typing responsive. A result shows the PDF label when supplied and the
physical file page. Highlight a visible span in either mode. Limit a
saved selection to one page and show that boundary. Bookmarks, last
page and preferred view use bounded atomic local reader state keyed by
hash, with format-specific positions. For a citation, reuse the
project-source snapshot, quote preview, locator validation and one Undo
step. A PDF label is a suggestion shown as **PDF page label**, since it
may disagree with printed ink. With no explicit label, show **File page
18 of 96** as navigation context and leave the citation locator blank.
The writer may edit or clear the suggested locator, including Roman
labels, without moving the source link. [EPUB quote flow](2026-12-04-epub-reader-and-side-by-side-design.md#quote-into-a-draft-and-cite-it)

## Source references for Brain

The source target is **edition key + attachment SHA-256 + zero-based
physical page index**. The existing edition key contains the work's
`NodeId` and the edition's `OpId`. The work ID provides the ordinary
Brain link and backlink. The hash identifies exact bytes across
duplicate names and material versions. Offer a page-level target even
without a text selection. A displayed page label, physical page number
and the title and credits captured at save are editable presentation
fields. Editing them keeps the target intact.

A highlight adds a bounded list of rectangles in unrotated crop-relative
PDF units, page crop and rotation, a character span in the versioned
layer, and a short exact quote and surrounding context. Version the
anchor independently from text normalization. Zoom, reflow and window
geometry never become part of the saved position. On the exact hash,
validate page and geometry, then reuse the rectangles. A compatible text
layer can restore the text span. If the layer has changed, reuse a span
only when quote, context and mapped geometry identify it uniquely on
that page. Otherwise open the page with the saved quote and a message
that the text selection could not be restored. A different hash needs
an explicit reattach after choosing and reviewing a new page or
selection. Keep the old reference available until confirmation. A
missing edition, file or page has a readable unresolved state, with
the note intact. Never jump to a different edition, page label or
approximate title match automatically.

Store one normal note per capture. Use the existing linked-note write
for the body and link to the work in a single journal operation. A
versioned, bounded source record in the note body keeps the page target
and capture details in that same write. The note renders as ordinary
text plus a source line. The current Brain app can give the source
line an **Open source** action and edit it through the capture form.
An older app can read the note and keep its normal link. If a generic
edit invalidates the source record, preserve the text and show an
unresolved source. Index it as a projection of the note for page
navigation and marks. Use existing note identities and edit paths
so deletions and restores change the visible marks with the note.
Commit the source and content together before showing **Saved**.
RC38 can read the small versioned reference without committing to
a relationship schema or Brain store. No new journal operation type
or required database is needed for RC37.

## PDFium and the HP Stream

Use pinned `pdfium-render 0.9.7` with `default-features = false` and
`features = ["pdfium_7881", "thread_safe"]`, against the exact
`pkgs.pdfium` library from the branch's Nix closure. The older bench
expression in `flake.nix` uses `pdfium-binaries`. The app should use
`pkgs.pdfium` and prove the packaged helper can bind, render and extract
without a host library. The bake-off saw a crash without `thread_safe`
and lost rotated text through `.all()`. Render into BGRA and convert as
needed for the presenter. The native Gray path dropped text and could
crash. At zoom, render viewport tiles with a clipped transform. Include
crop and rotation in that transform and map hits back to the original
coordinates. One engine supplies both boxes and pixels. [Packaged
engine evidence](2026-11-22-pdf-reader-ocr-research.md#sandbox-evidence-december-2026)

Keep PDFium in one unprivileged, killable helper with a narrow versioned
protocol. Reuse the EPUB bitmap worker's process lifecycle and isolation
patterns, with PDF-specific limits and a verified read-only file
descriptor. Give the helper no network, Drive credentials or access to
manuscripts. Validate file size and all reply lengths, geometry and
allocation arithmetic before use. A cancellation, timeout or helper
exit retires outstanding replies and leaves the desk usable. A fresh
explicit open can retry. Disable PDF scripting, actions that launch
programs or fetch URLs, and embedded-file execution.

Start with these qualification limits on the Gemini Lake laptop with
4 GB RAM and 32 GB eMMC. These are proposed limits, with on-device
measurements pending.

| Resource | Initial limit or target |
|---|---|
| Work queue | One helper and one running page operation. Coalesce to the newest visible request and prioritize it over search between pages. One staging or download job at a time. Cancel or reap a stalled job within 1 s of cancellation. |
| Inputs and deadlines | Stream PDF reads from a descriptor. Start with a 256 MiB PDF limit, 5 s per open, extract or render request, and 30 s active scan time per search. Report limit failures or partial results in the reader. Apply an initial 256 MiB helper address-space ceiling and verify it with the packaged library. |
| Text and raster | 16 MiB combined retained text, mapped layout and results, at most the current and one adjacent page of laid-out text. Keep at most 200 search results, with a notice at the cap. Use an 8 MiB raster budget including in-flight PDF tiles and live reader frames holding tiles. A 1366×768 BGRA viewport is about 4 MiB. Use clipped tiles of at most 512×512 pixels, charge retained bytes before queuing work, evict out-of-view tiles, and apply the budget across any visible reader layers. No persistent render or full-book text cache. |
| Foreground and disk | On the laptop aim for p95 under 1 s to the first local page, 200 ms for a warm page turn, 50 ms key-to-frame while searching in a paired desk and 2 s to a first representative match. Aim for at most 96 MiB incremental combined peak PSS for Grimoire, helper and Sway over Write alone. Record per-process RSS as well, release caches on close, use project and backup free-space accounting, and measure the incremental Nix closure. |

Test cold and warm on eMMC and on battery. Record timings, peak RSS and
PSS, disk use and fixture hashes for a long and a near-limit PDF, rotated
and vertical CJK text, a mixed text/scan book, high zoom and repeated
resizes with Write active. Track the research rows for actual hardware,
packaged bind, helper startup, rendering, extraction, composition and
wide Hanzi (1–6 and 11). Row 12 applies if Foot image presentation is
introduced. OCR measurements (7–10) go with RC40. Earlier sandbox
results used small fixtures. The newer synthesis fixes memory accounting
in the raw render report, and the viewport estimate still needs measurement
with real buffers and tiles. [HP Stream measurement record](2026-11-22-pdf-reader-ocr-research.md#hp-stream-measurement-record)

## Build order

Each row is one implementation session after approval. Paths in this
table name the expected work areas. New module and test names are
proposals. Keep shared Grimoire files to small hooks and keep the
PDF-export code in `crates/grimoire-core/src/pdf.rs` separate.

| Session | Files and result | What the offline tests prove |
|---|---|---|
| 1. Package the helper | `Cargo.toml`, `Cargo.lock`, new `src/bin/wros-pdf-reader.rs` and `src/pdf_reader/`, `nixos/pkgs/rust-packages.nix`. Reuse the worker lifecycle from `src/epub_image/`. Read page facts and return bounded character data and BGRA tiles. | Packaged smoke binds the pinned library, extracts rotated text and draws both text and colored pixels. Truncated, password-protected, oversized and hung fixtures produce bounded errors. Bad replies, cancellation and helper exit leave the host usable. |
| 2. Open and navigate in the terminal | `src/app/read.rs`, new `src/app/read/pdf.rs` and reader state, `src/app/overlays/help.rs`, PDF help. Open current hash-stored attachments, jump by file page or PDF label, and persist last place and bookmarks. | An 80×24 driven test opens and resumes the existing attachment, disambiguates duplicate labels and marks text, blank, mixed, encrypted and unsupported pages distinctly. EPUB stays readable. |
| 3. Fit, find and select text | `src/pdf_reader/`, `src/app/read/pdf.rs` and existing reader interaction seams. Use the tracked `pdf-fixtures/` corpus plus small synthetic cases. | Rotated/cropped pages, ligatures, accents, columns, tables, wide and vertical Hanzi retain mapped positions or report uncertain order. Fixture 07 checks search aliases, conservative copy, unchanged mid-line hyphens and equal anchor geometry. Cancellation and page eviction leave stable selections. |
| 4. Show Original page | `src/app/read/pdf.rs`, `src/app/pair.rs`, `src/display/desk.rs` and existing bitmap path in `crates/wros-wayland/`. Wire zoom, pan, view switch, page overlays and keyboard/pointer selection. | A clipped and rotated tile matches the expected viewport, hit testing maps to the same source span as fitted text, and stale or retired replies never reappear after resize or focus change. Allocation and cache tests hold at high zoom. |
| 5. Capture and cite | `src/app/read/pdf.rs`, `crates/grimoire-brain/src/bounded_store.rs` and a small reference codec, existing Outline/Brain view and `src/app/overlays/sources/quote.rs`. | One save creates a note and work backlink. Reopen, crop, rename, delete/restore, missing bytes and same-hash recovery behave as specified. Different bytes stay unresolved until confirmed reattach. Citation and quote tests cover Roman labels, unlabeled pages, edited details, a stale target and one-step Undo. |
| 6. File PDFs and audio readably | `crates/grimoire-brain/src/library.rs`, `library/epub.rs`, `bounded_store/epub.rs` and a WrOS-owned shared filing module, plus Library preview hooks in `src/app/read/`. Reuse the transaction for review, confirmation and correction. | Exact duplicates, Unicode and case collisions, shared ownership, legacy attachments and existing targets preserve IDs and bytes. Inject a stop at every publication checkpoint and exercise low disk, changed inputs and cancel. Snapshot/restore retains the compatibility links. Run existing EPUB filing tests. |
| 7. Review metadata | `src/app/read/`, `src/catalogue/`, import picker and helper metadata reader. Wire local suggestions, explicit lookup and edited fields into the Library review. | Fixtures cover missing and contradictory Info/XMP, exact IDs, close and competing matches, offline and delayed replies, existing edition credits and edits while a lookup runs. `FixtureFetch` proves the opt-in, allowed request fields and that closing or cancelling submits no import. |
| 8. Add the inboxes | `src/app/overlays/import.rs` and its media submodules, `src/backup_service.rs`, user-session `os/scripts/wros-backup`, local and fake-Drive tests. Extend the EPUB listing/copy seams. | A bounded scan handles a growing file, symlinks, unavailable Drive, same-name siblings, changed revisions, disconnection, cancelled and retried download and exact duplicate on restart. Confirmed local data survives remote deletion. Source bytes and unrelated Drive files remain untouched. |
| 9. Qualify the reader | New `nixos/tests/pdf-reader.nix`, registered in `flake.nix`, plus the measurement record in `docs/HARDWARE_CHECKLIST.md`. | The reader VM covers native Sway, Foot and console, a live Write pair, two modes, focus, lock coverage, a saved Brain note and a draft citation. On the laptop, run the memory and latency checks above. |
| 10. Qualify Library and rollback | New `nixos/tests/library-drop.nix`, registered in `flake.nix`. Check `CHANGELOG.md`, `README.md`, tutorial and keyboard reference against shipped behavior and update network and rollback docs. | The drop VM uses local and fake-Drive inputs through review, rename, restart and recovery. Run the existing backup, citation and rollback regressions below, including the previous generation's round trip. |

Update in-app help with each writer-visible change, including **F1**
context, action names, keys, the menu and where files are kept. Check
help against both terminal sizes. For the finished implementation,
run GitHub VMs `pdf-reader` and `library-drop` plus `epub-reader`,
`pair-session`, `wayland-session`, `wayland-lock`, `import-book`,
`mla-paper`, `brain-backup` and `update-goback`. Qualify the actual
previous generation using a Commonplace and project written by this
build. Verify boot, ordinary note text and backlink, Library entries,
attachment bytes, citations, edit and backup/restore. Return to the new
generation and verify opening the same PDF page from Brain. Use fixtures
and local encrypted snapshots for the checks. See [Hardware checklist](../../HARDWARE_CHECKLIST.md)
· [NixOS updates](../../NIXOS_UPDATES.md).
