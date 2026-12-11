# WrOS, Neon round 84: real-size mock-ups for Brain, Library and Review

No code changes to the app. Base: `development` of j5cfk7qm49-web/WrOS (read-only). Deliver a zip
named `WrOS-Neon-result-r84` with HTML mock-ups, PNG screenshots of each at real size, and
`NEON_REPORT.md`.

## Why

WrOS is in a development sprint. Brain becomes a connected outliner in RC36, and the owner must pick
its look before it is built. Read first: `docs/ROADMAP.md` (sections "Brain and its visual design"
and "PDF reader and Library"), `docs/RC-FORWARD-DESIGN-NOTES.md` ("RC38 decision brief: Brain and
visual language"), `docs/superpowers/specs/2026-12-11-pdf-reader-and-library-design.md` on branch
`sprint/pdf-library-design`, and the current Brain, Library and Review screens in `src/app/` and
`assets/help/`. Match WrOS's existing look: Unifont, its current colours, `Esc` opens the menu,
the bar, the sway desk with up to four views.

## The owner's settled decisions (do not reopen)

- Every bullet (block) is its own item: it can be linked, tagged and given fields. Pages are items
  with children.
- The same editable item can sit in two outlines at once (shared placement). Show how a writer sees
  that an item lives elsewhere too, and what deleting it here does.
- Links are quick by default (`[[`), with optional named, directed relationships (supports,
  critiques...) and backlinks.
- Types and fields: an item can have several types; types can extend others; essential fields mark
  an item incomplete but never block saving; visibility is separate from essential.
- Saved searches have filters, connection filters and a full query language (recursive paths,
  custom rules). Show the simple filter view and the query view.
- Clean by default, with more information revealed on demand; preferences remembered.
- PDF and EPUB highlights and notes land in Brain linked to the book and page.

## What to draw

Two coherent treatments (A and B) of the same screens, at **80x24 terminal** (monospace text grid)
and **1366x768 graphical** (sway desk). For each treatment:

1. Brain outliner, clean view and detailed view (types, fields, backlinks shown).
2. An item with a shared placement and with named relationships.
3. Saved search: filter view and query view, with results.
4. Write + Brain side by side (graphical) and the terminal fallback.
5. Library list with a PDF under review (metadata with uncertainty) and Review (cards) briefly.
6. One day-theme example for one screen, with contrast ratios.

Annotate every screen with its keys and mouse actions. Keep keyboard and terminal use first-class.

## Report

`NEON_REPORT.md`: what each treatment optimises for, a table comparing A and B, open questions for
the owner (only real ones), and the files in the zip. No credentials, nothing pushed.
