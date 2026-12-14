# Brain outliner for RC36

## Decisions for the owner

1. **Approve what repeats when you place a block twice.** Its words, fields, links
   and child outline are shared. Each location has its own position and folded
   state. Removing one location leaves the others. Deleting the item hides it
   everywhere and leaves its children available for refiling.
2. **Visual treatment: chosen (owner, 2026-12-11, from Neon round 84).** A hybrid:
   Treatment A's quiet clean view for outlining and writing; Treatment B's
   right-hand Inspector pane for the detailed view (the outline never shifts);
   Treatment B's side-by-side local-versus-suggestion table for PDF import review.
   On 80x24, Write keeps its full width and `Ctrl-O` opens a 6-row Brain peek
   drawer at the bottom (Treatment A). The day theme is Daylight Slate; boot and
   the lock stay dark. The dark theme's dim colour rises from `#5f7a63` to
   `#7c9980` to meet WCAG AA. The mock-ups are kept in the coordinator's work
   folder (`rc36-work/neon-r84`).

The RC36 sprint decisions stand. Loro holds the synced history. SQLite serves
searches from a rebuildable index. The coordinator's storage choice is the
implementation baseline, subject to the owner's veto. The menus currently call
these views **Outline**, **read** and **Study**. This spec uses Brain, Library and
Review for the features and preserves the existing entry points.

## What a writer can do

- **Catch a thought.** In the terminal, open **Outline** with `Ctrl-K` or the
  view tile and press `t` for Today. Press `n`, write a bullet and press
  `Enter` to save. The next `n` starts a sibling. **New child…** adds a
  bullet under the selected item. In browse mode, `↑/↓` select, `→`
  unfolds a branch or selects its first visible child, `←` folds it
  or selects its parent, and `Enter` edits the selected bullet.
  `Tab` indents under the previous sibling,
  `Shift-Tab` outdents, and `Shift-↑/↓` reorder. `p` opens Pages. From the
  Pages list, `n` creates a named page. **Show as page** opens any item in its
  own outline and can add it to Pages without changing links or children.
- **File once, find twice.** On an interview bullet in Today, open **Place
  existing item…** from the action menu or `Ctrl-K`, pick the bullet by title
  or ID, and choose a position under a project page. Editing at either location
  updates both. `i` shows its locations and the route back to each. On a
  placement, `Delete` removes this placement at once, with Undo, and leaves the
  item's other locations (owner, 2026-12-11). `Shift-Delete` opens **Delete item
  everywhere…**, which confirms the item and its placement count. When the location is inside a shared parent's child list, the
  removal preview names the parent and explains where the same row will vanish.
  An item with no remaining placement is still in **Unfiled**.
- **Connect ideas.** From a selected bullet, `@` opens the target picker for a
  simple link. In a draft, keep the existing `@` edition picker and `@@`
  escape. **Add relationship…** can record “this interview supports that
  claim”, with a direction and an optional explanation. `b` shows incoming
  links and `o` outgoing ones. `Enter` on a connection opens the other item
  or its recovery details. Use `i` for relationship details and to follow a
  link target from a field. A word in prose stays prose until the writer links it.
- **Add structure as needed.** Press `#` for tags, `f` for a value and `g`
  for Types and fields. **Add type…** can give the interview both Interview and
  Source. Its inherited Interview date can be marked essential and hidden
  by default. Save the rough note without a date, then use **Incomplete items**
  to find it later. Before tightening permitted values, review the affected
  notes and the values they would retain. Open **Conflicts** to compare
  concurrent values and decide what to keep.
- **Find a set of notes.** Use `/` for a phrase, `#tag`, `@title` or
  `field=value`. Use **Edit query…** from the same prompt to join fields and
  relationships. `s` saves a query on the selected item and `r` runs it.
  Result rows open the same editable items. **Show placements** finds locations.
  `Esc` cancels a running search before it backs out of results. A timed-out
  or cancelled query leaves its editable definition available.
- **Read and study.** In the reader, `Ctrl-K` gives **Save highlight to Brain**
  for a selection or **Add note to Brain…** for the current location. `Enter`
  confirms the capture. Back in Brain, `i` then **Open source** returns to the
  saved passage or explains why it cannot. **Make card…** opens an editable
  card draft with a link to the capture. In Study, `f` chooses a tag or saved
  query, `Enter` reveals the answer and `0`–`5` grades it.

These keys are scoped to the focused view and mode. In a draft, `Enter` or
`Ctrl-S` saves, `Esc` cancels and text keys edit the draft. In a picker,
`↑/↓` and `Enter` choose an entry. Existing undo and redo keys apply to
local edits. A draft keeps its item, placement context and base revision
through focus changes. A failed save keeps the draft. A moved, changed or
deleted target prompts for a refresh, comparison or recovery before writing
where the writer did not intend. Modal focus stays with the prompt. `F1`
opens the help for that context.

In Sway, `Super+3` opens Outline. Clicking a row selects it, the fold
control expands it and the row menu offers the same actions as the keyboard.
Use the existing desk split, focus and resize actions for Write beside
Brain. Each pane keeps its cursor and folds and observes the same committed
data. Narrow panes use a one-column outline and one details screen at a time.
The existing focus/full-view fallback gives the prompt room on a small tile.
Console and Foot retain the tile and palette paths and usable single-view
navigation at 80×24. Remember per-view choices for fields, tags, connections
and incomplete reminders. In compact mode, status is discoverable in details
and the incomplete/conflict lists. Warnings and selected rows have text or
another non-colour cue. Theme, typography, spacing and the graphical controls'
appearance follow the owner's mock-up choice.

[Published keys](../../../assets/help/24-every-key.md) ·
[Existing Outline](../../../src/app/outline.rs) ·
[Graphical desk](../../../src/display/desk.rs)

## What Loro keeps

Keep the application-owned causal edit journal in `PagedLoroStore`. Loro
stores and exchanges the operations. WrOS interprets their domain meaning.
An operation identifies its author, causal dependencies and versioned
payload. One user command can publish several ordered subchanges in one
checked update. A complete local command is durable before **Saved**.
Undo records the inverse of the writer's action with its own identity and
observed dependencies. A newer or concurrent edit remains available even
when it prevents an exact undo. Keep full history, including deletes, losing
alternatives, source reattachments, and earlier saved queries. Checkpointing
keeps this history. It can retire covered journal files under the existing
rules.

| Record | Stable identity and contents |
| --- | --- |
| Item | Existing `NodeId`, including clock/device notes, Today dates and built-ins. Keep the existing external strings. A block has a body. A page is a block with its own child outline and an optional entry in Pages. Items may be works, captures, schema definitions or ordinary bullets. |
| Placement | `PlacementId`, child item ID, parent item ID or outline root, ordered position and lifecycle. A placement points to an item. It owns neither the body nor the child list. |
| Edge | `EdgeId`, from/to item IDs, relation kind, optional details and lifecycle. Plain references use a built-in kind. Named kinds have stable IDs and editable labels. Several edges can connect one pair, even with the same named kind. |
| Type and tag | Stable item IDs for their definitions, separate relations for direct type membership, type extension, tag membership and tag parentage. A tag can have subtags. A type can extend several types. They have distinct meanings. |
| Field | Keep `FieldId`; a definition carries a name, value kind and optional permitted set or target-type filter. A type-to-field binding adds constraints, cardinality, essential status and visibility. Each stored value carries its originating operation and, for a collection, a stable entry ID. |
| Saved query and source | A query belongs to a stable item and has a versioned definition. A capture belongs to a stable item and carries its reader-specific [source record](#reading-and-review). |

Use namespaced IDs derived from the creation `OpId` and a slot when an
edit creates several records. Legacy-derived IDs use a separate namespace
and a collision-free encoding of their existing keys. Database row numbers,
Loro container IDs, filenames, titles and outline paths stay out of public
identifiers. Routes are sequences of placement IDs and can be refreshed from
an item ID when the route moves. Record a stable library identity in the
versioned Loro data. An isolated restore retains that identity and uses a
fresh writer identity.

### Placement and deletion

The outline is a directed acyclic graph from parent items to child items. A
child placed under a shared item appears wherever that parent is unfolded.
Moving one placement under a different parent changes that placement ID's
parent and order. It keeps the child, the child's own outline and its other
placements. The UI previews effects when editing a shared parent's child
list. Position edits refer to stable sibling placement IDs and record an
ordering key, with the placement ID breaking ties. If a sibling anchor has
gone, preview appending to the destination. The browse cursor keeps the
current route; a stale route falls back to the closest surviving ancestor.

Validate a local add or move against the current graph and refuse a
self-placement or a path back to the parent. Concurrent operations can create
a cycle even when each passed locally. Visit causally maximal position
candidates in descending operation and placement ID order. Admit the first
valid candidate per placement, checking cycles against already admitted
positions. Keep competing moves and cycle-causing candidates, with their
original destination and an explanation in Conflicts.
Choose another position or restore a valid candidate explicitly. This
deterministic visible projection also applies to type-extension and tag-parent
cycles, with a separate graph for each. Explicit references and named
relationships may form cycles.

| Action or merge | Result |
| --- | --- |
| Remove placement | Tombstone that placement. Other placements, incoming links and the item survive. Removing the last position exposes the item in Unfiled. |
| Delete item everywhere | Confirm the item and its placement count. Tombstone the item and hide its incident placements. Children retain their own identities and other placements. Live children left without a reachable location can be opened through Unfiled, which shows unplaced outline roots and their children. Edges to the item retain its ID and show a deleted target. |
| Remove placement concurrently with edit through another placement | The removal still applies. The edit remains on the item and appears in its surviving locations or Unfiled. A move concurrent with removal of that same placement stays recoverable as a placement conflict. |
| Delete item concurrently with edit or add placement | Item deletion controls visibility. Keep the edit and placement proposal and show the conflict in Deleted items and from incoming links. Compare and restore explicitly. The edit never resurrects the item by itself. |
| Restore | Restore the observed tombstone or choose a new destination. Placements hidden only by item deletion can reappear if valid. Explicitly removed positions stay removed. Missing parents or cycles leave recoverable proposals. An independent concurrent deletion still needs review. |

**Copy block** makes a new identity; **Place existing item** shares the
original. Query, backlink and search rows refer to the item only, so they
cannot issue a placement removal without choosing a location. Backlinks
are reverse views of the stored edge. A link to unavailable content shows
the last known title when available and offers the known recovery path.
Use an edge's ID for editing or deletion. Reserve an item identity
derived from that ID for future promotion. Promotion can add a linked item
without rewriting other references to the original edge. RC36 needs
direction, a named kind and an optional text detail, with causal alternatives
for each editable property.

### Types, values and conflicts

Types inherit their ancestors' bindings. A tagged item has its explicit tag
and can be found using an opt-in “include subtags” filter. Tag membership
neither assigns a type nor adds its fields. The same field ID inherited by
several routes appears once with its sources. Two distinct fields named
“Date” keep both IDs and are shown with a type or defining name for
disambiguation. Renaming either changes labels in pickers and queries.

Essential is effective if any active binding requires the field. Visibility
defaults to shown if any active binding shows it, with a local writer
override. Incomplete means an essential field lacks an agreed, valid,
nonblank value. Invalid or conflicting values have their own indicators
even on optional fields. A schema conflict (such as one versus many, or
incompatible target-type restrictions) shows the competing definitions
and origins. Enforce compatible restrictions together for new entries.
Treat explicit allowed values as a set, and target-type choices within one
restriction as alternatives. A target may satisfy a restriction through
inheritance. Across restrictions, require every restriction to be met.
Disagreeing cardinalities or disjoint finite value sets need an explicit
schema decision. Validation of existing values records exceptions.

Use typed values for text, a finite number, date, URL, choice, item link
and file hash. Keep the original imported representation for display and
recovery. Choice entries have stable IDs; retiring a choice keeps old
assignments readable. Type/field/tag retirement retains references and
old values. A schema preview shows affected counts and examples, including
missing essentials, excess values, changed validity and dependent queries.
It is cancellable, uses a pinned revision and refreshes before confirmation
if data changed. Accepting it publishes the schema change. Converting
values is a separate explicit edit.

Concurrent versions of text, a single value, a query, an edge property
or a definition remain causal alternatives. For overlapping edits keep
the full alternatives and label any provisional display; a resolve edit
names every variant the writer saw. An unseen concurrent variant stays
open. Keep disjoint multi-value adds, remove only the observed entry IDs
and surface concurrent edits to the same entry. Tags and direct type
membership use observed removal of additions, with concurrent additions
remaining visible. A deletion records what was observed and the merge
still exposes a concurrent add/remove when the writer needs to reconcile
the result. Keep historical grades append-only. Never overwrite one device's
version with another because it has a newer wall-clock time.

### Today's notes and Go back

Existing notes already have IDs, causal text tokens, one parent and
ordered siblings. Retain the v1 operations and interpret them as a
compatibility view of the same data. Derive one permanent placement ID per
legacy item from its `NodeId`. Preserve named roots, Today, ordering,
legacy join aliases and retained text, and replay old Undo and frozen-member
subtree Delete/Restore with their original meanings. An older editor
deleting a subtree still names item deletions for exactly the members in
its record. Additional graph-only descendants outside that set keep their
data. A newer editor uses the item and placement actions above.

Map the v1 plain link pair to a stable plain edge ID, including historical
remove/re-add. Keep legacy tags as tags. Where a tag already supplies
fields, derive a companion type and effective membership from that tag so
the old values and field behavior survive. Keep that legacy binding
identifiable in details. Give independently added types and tags their
own assignments. Preserve built-in bibliographic slots and their namespaced
IDs. Lift a legacy field string to one entry, marking unparsable values
and exposing alternate versions. Map each existing `SavedQuery` variant
to its equivalent, including legacy text match/ranking and raw legacy
field equality. This interpretation is repeatable from the original
history, including after a restore. Library works, editions, media and
Review keep their existing keys and records.

New items and ordinary body edits still emit the existing v1 operations.
For legacy multi-token bodies, address edits to the existing tokens so
their history and alternatives survive.
Keep the Library and Review writes in that compatible form. Publish
new graph actions and their versions in a separate **Loro root namespace
in the same document**, outside the old edit maps and page directory.
Never write unfamiliar JSON variants into an old edit page. Use existing
checked journal files and the same manifest/engine contract. A command
with both parts commits them together. Link mirror operations to their
graph command by ID so replay applies each semantic change once. Give
graph operations a separate ID namespace so an old writer can advance
its v1 clock without colliding with graph-only operations it cannot see.
The new writer allocates clocks above observed dependencies, keeps v1
dependency references within v1, and lets graph operations observe causal
tips in both. An unmapped v1 write made while rolled back is imported
as an ordinary v1 action. If it changes a property previously given a
graph-only representation, retain both versions and surface the overlap.
An old display cannot establish that the writer saw a graph-only value.

On Go back, an older release should open the same Commonplace and expose
ordinary words, the work links, editions and Review history it understands.
Its outline shows at most one compatible location per item. Ordinary moves
can update that location when the old forest can represent them. New items
otherwise get a visible compatible location, and a new item deletion
uses v1 deletion of that item only, with surviving children refiled in the
compatibility forest if needed. Record compatibility-only position updates
with the command so they do not move the canonical graph placements.
Write representable tags, plain links and legacy query forms through their
v1 operations. Mirror a compatible single value on a legacy field with its
existing `FieldId`. Keep the last compatible value when a field grows
beyond v1. Additional placements, named edges, extended schemas and full
queries reappear on return to RC36. Retain any previous simple query as
the fallback after upgrading it. For a fresh advanced query, the saved
item's ordinary text is readable in the old app.

This is a release gate, with a disposable fixture written by a shipped
reader, then opened and edited by RC36, then opened, edited, checkpointed
and backed up by the exact Go back build, and reopened by RC36. Exercise
journal-only and checkpoint states, unknown root preservation, the actual
old and new Loro pins, old writes after graph-only commands, unresolved
conflicts, cache rebuild and an isolated restore with a fresh identity.
Verify any older builds still on laptops under the release checklist.
If a shipped binary cannot reopen or round-trip the proposed files,
stop format activation and take the evidence to the coordinator. Keep
projects, accepted citations, existing backups and unrelated reader data
in place.

The gate is a recorded run, not a reading of the normal test results:
`shipped_rc35_round_trips_journal_only_and_checkpoint_stores` is ignored
in an ordinary `cargo test` because it needs the shipped binary. Before
format activation, the release owner runs it with
`WROS_BRAIN_GO_BACK_BINARY` set to the exact shipped RC35 `grimoire`,
covering its journal-only and checkpoint passes, and keeps the output,
the binary's SHA-256 and the candidate commit with the qualification
artifacts. Format activation waits for that recorded pass. The steps are
in [the release checklist](../../RELEASE_CHECKLIST.md#check-brain-go-back-before-format-activation).
The fixture publishes real placement commands and checks that RC36 replays
the Outline after RC35 writes and checkpoints. The part that needs no
shipped binary runs in every test pass as
`placement_commands_replay_after_reopen_and_checkpoint_restore_r112`.

[Model](../../../crates/grimoire-brain/src/model.rs) ·
[Loro adapter](../../../crates/grimoire-brain/src/loro_store.rs) ·
[Journal](../../../crates/grimoire-brain/src/storage.rs) ·
[Release checklist](../../RELEASE_CHECKLIST.md)

## Index and search

### One Rust interface

Keep SQL and SQLite row types in the implementation in `grimoire-brain`.
The app, Library, Study and exporters use the same Brain interface. Existing
`PagedBrain` entry points can forward to it during the change. The interface
uses WrOS IDs and domain records and needs these operations.

| Operation | Contract |
| --- | --- |
| Open read revision | Return an immutable indexed view with a stamp identifying the library, authoritative frontier and projection schema. Include the index's status. |
| Read item, children and connections | Distinguish live, unfiled, deleted, pending and missing. Page child placements and incoming/outgoing edges in stable order. Read schema, effective types, field values, conflicts, Library editions and due cards from the same revision. |
| Run query or schema preview | Accept a checked WrOS query or change proposal, a read revision, limits and a cancellation token. Return typed rows and a continuation tied to that revision or a structured reason the request could not finish. |
| Advance or rebuild | Apply a normalized domain delta from one known revision to the next, or build from a frozen logical history. Publish the result only if it is internally complete. No index call can mutate Loro. |

The conformance suite runs the same operations against the logical reference
model and SQLite, and specifies the rows, ordering, visibility, conflict
states, stamp and cancellation outcomes for any future index. A graph
engine can implement this interface without becoming a second replicated
store or changing saved queries. SQLite already builds offline with pinned
`rusqlite 0.43.0` and bundled `libsqlite3-sys 0.40.0`; add no engine.
CozoDB is outside this choice. Index placement by parent/order and child,
edges by source/kind and target/kind, direct membership and parent links
in each direction, and typed fields by field/value and item/field. Reuse
the FTS and Library/Review indexes behind the same boundary. Walk ancestors
from matching types as needed. Limit cached inheritance and validation to
affected types and items instead of materializing all graph reachability.

Save to the journal first. Apply a small projection delta in one
transaction, including its new stamp. An interrupted transaction, bad
integrity check, different library or stale stamp triggers reconstruction.
Use a distinct versioned cache location for the graph so Go back can
rebuild its own view. Build a replacement beside the active cache from a
pinned durable revision. Batch replay and index insertion on a single
background worker with yields, capped memory and disk-backed staging.
Full-history `project()` currently builds an in-memory model; keep it as
the small-fixture oracle. Implement a bounded replay path for the large
rebuild before it becomes an ordinary app operation. Check free space
before staging and during growth. An over-budget or failed build leaves
the journal and existing cache intact and reports the problem.

After validation, catch up with intervening durable edits and activate the
new index at a revision boundary. Readers pinned to an older generation can
finish or expire; retire its files after the last handle closes. A crash
before activation leaves the last complete view available at its old
revision and the new build retryable. Show **Updating index** on a stale
view. Keep coherent basic reading where available and save drafts against
the current authority. A command that cannot validate against the current
revision keeps its draft and waits for a fresh view. Recheck selected item
and schema revisions before applying a query result or preview.

RC25's physical HP Stream results support this choice for ordinary reads
and writes. The aged stage-1 fixture held 50,000 live notes and 500,000
operations. It opened and fetched the first note in 414.2 ms p95, searched
in 42.7 ms p95 and used 154 MiB peak process-tree RSS at checkpoint.
It wrote 55.8 KiB per ordinary edit against a 64 KiB limit. The SQLite
ledger prototype opened faster but used about 1,188 MiB for the store and
retained generations, compared with 173 MiB for paged Loro in that
comparison. These measurements cover a prebuilt flat projection and the
recorded checkpoint workload. Cold rebuild, recursive queries and graph
write amplification still need feature acceptance on the target. Keep
query and rebuild work out of the input loop and update only touched facts
on ordinary edits. No comparative storage benchmark program is in scope.

[RC25 initial results](../../evidence/rc25-brain-bench.md) ·
[RC25 storage decision and HP Stream results](../../evidence/rc25-brain-alternatives.md) ·
[Projection](../../../crates/grimoire-brain/src/projection.rs) ·
[Search](../../../crates/grimoire-brain/src/search.rs)

### WrOS query form

Use a small relational rule language with a versioned AST. The saved form
contains typed literals and bound stable IDs for items, fields, types, tags
and relationship kinds. In the editor, a reference picker turns a readable
`@name` into its ID. If a name is ambiguous, choose from matching
definitions before saving. Render saved IDs with current names and show
missing definitions. Keep unknown query versions for newer readers.
Imported or merged query definitions are checked before execution.

```text
program    = rule* "return" "(" variable ("," variable)* ")" "where" body "."
rule       = "rule" call ":-" body "."
body       = clause ("," clause)*
clause     = call | "not" call | term compare term
call       = name "(" term ("," term)* ")"
term       = variable | string | number | date | bool | bound-id
variable   = "?" name
compare    = "=" | "!=" | "<" | "<=" | ">" | ">="
```

One predicate may have several rule clauses (union). Shared variables
join facts. Variables in comparisons, heads and negated calls must be
bound by positive calls. Negation applies to a completed lower stratum.
Recursive rule groups may use each other's positive results and can
contain several recursive calls. Functions that construct new IDs or
values, writes, file access and unbounded generators are outside the
grammar. Built-in typed facts include `item`, `text`, `tag`,
`tag_under` (including self), `direct_type`, `type` (including inferred
ancestors), `extends`, `value`, `edge`, `placed`, `source`,
`incomplete`, `conflict`, `alternative` and `unresolved`. For example,
`alternative(?item, ?field, ?value, ?edit)` exposes a field conflict's
values with their provenance, and `unresolved(?edge, ?target, ?reason)`
finds dangling links. Use the same typed equality and ordering in the
reference model and the index, including UTC-independent date comparison
and a total, locale-independent sort for pagination.

Normal facts use active placements and live items, including Unfiled.
`value` includes agreed valid values. Unresolved endpoints have an
explicit diagnostic relation. Provisional choices and stale or invalid
fields are available via diagnostic relations so disputed facts stay out
of ordinary assertions and negative tests can be written knowingly.
Results have set semantics and a stable total sort using projected columns
and IDs. An item list returns distinct item IDs. A placement or edge list
can return its identity explicitly, and a multi-column result can show
the joined records. Study requires an item ID result column and one
completed query evaluation before starting a filtered session.

The examples are separate saved queries. Names shown with `@` stand
for picker-bound IDs.

```text
# Filter by text and field. Dates use YYYY-MM-DD literals.
return (?i) where text(?i, "tidal marsh"), value(?i, @InterviewDate, ?d),
  ?d >= 2026-01-01.

# Filter through a named outgoing connection.
return (?i) where edge(?e, ?i, @supports, @EstuaryClaim).

# Join across a connection and another item's field.
return (?i, ?p) where edge(?e, ?i, @interviewed, ?p),
  value(?p, @Town, "Bayview").

# Follow chains of supports, in either a flat result or a filtered list.
rule reaches(?a, ?b) :- edge(?e, ?a, @supports, ?b).
rule reaches(?a, ?c) :- reaches(?a, ?b), edge(?e, ?b, @supports, ?c).
return (?i) where reaches(?i, @EstuaryClaim).

# Inferred membership. FieldInterview can extend Interview.
return (?i) where type(?i, @Interview), incomplete(?i).

# A reusable custom rule. Two clauses give two ways to need follow-up.
rule followup(?i) :- type(?i, @Interview), incomplete(?i).
rule followup(?i) :- type(?i, @Interview), tag(?i, @ToCall).
return (?i) where followup(?i), not tag(?i, @Closed).

# An explicit subtag filter and a placement join.
return (?i, ?p) where tag(?i, ?t), tag_under(?t, @Research),
  placed(?p, @EssayDraft, ?i).
```

Allow `#` comment lines in the advanced editor. Compile simple filters
to bound SQL predicates and FTS parameters, joins to indexed joins,
safe negation to `NOT EXISTS` and rule alternatives to `UNION`.
Quote text for FTS matching according to the WrOS text operator.
Never splice user input into SQL identifiers or statements. A linear
self-recursive rule can use a recursive CTE with `UNION` on its fact
tuple, so repeating a cycle adds no new fact. The same approach handles
ancestry. For recursive groups or rules with several recursive calls,
evaluate deduplicated rule facts to a fixed point using indexed temporary
tables. The compiler emits bound joins for each delta round; the Rust
runner schedules rounds and stops when no new tuples appear. A limit
reached before the fixed point is incomplete, including for dependent
negation. Engine SQL and execution plans are disposable.

Start with budgets of 16 KiB of query text, 32 rules, 128 clauses,
1,000 returned rows (pages up to 100), 50,000 staged rule candidates
across rounds, and a one-second wall deadline per interactive run. Tune
these implementation defaults on the HP Stream. A CTE that reaches its
bound must report it before the result is used. Use a read-only index
connection with private scratch tables, and use SQLite's progress and
interrupt facilities to bound work inside joins and sorts as well as
between rule rounds. Bound temp/cache memory and disk use, including
sorts and a large CTE's working set. A new search, view close or `Esc`
cancels the old request.
Discard late results by request and revision ID. A row cap reports
truncation. Work or time exhaustion reports **Query limit reached** with
the relevant limit and a way to refine the query. Cancelled or incomplete
results cannot drive a Review session or batch action.

## Reading and Review

Keep one capture item per PDF or EPUB highlight or note. Its body and
plain link to the Library work use the existing linked-note write
(`create_tagged_note_with_links` and the `NoteCards` envelope). The reader's
bounded versioned record travels with the body in the same durable edit.
The capture form separates editable labels and received quote evidence
from the physical target. Use the PDF team's record and version as the
contract. Brain projects it and passes it back to the reader; there is
no second editable page-anchor record in the graph. A capture body edit
preserves the record; an invalid or unsupported record is retained and
reported. Reader marks and Brain source links derive from the same capture
and its lifecycle. Removing a placement leaves the mark; deleting or
restoring the item hides or restores it. Save retries use the original
command identity and do not duplicate captures. Quoted source text and
the source record cannot accidentally create cards. A capture can use the
existing envelope with an empty card list. **Make card…** starts a
separate linked draft.

- **PDF.** The target is `EditionKey { work: NodeId, edition: OpId }`,
  attachment SHA-256 and zero-based physical page index. A page note
  can stop there. A selection also carries bounded crop-relative
  unrotated PDF rectangles, crop and rotation, a span in the versioned
  text layer, quote and context. Page labels and captured title/credits
  can be corrected without moving the target. On exact bytes validate
  the page and geometry. A changed layer may recover the span only on
  a unique quote/context/geometry match on that page. Otherwise open
  the verified page and show the saved quote and selection warning.
  A changed hash needs explicit, previewed reattachment with the old
  target kept in history.
- **EPUB.** Use the same edition/hash envelope with a separate EPUB
  locator version. Reuse the reader's normalized spine href and
  width-independent `reading::Place` for a point. A highlight uses a
  bounded span in one spine item with two logical endpoints, CFI where
  representable and exact quote/context. It extends the existing point
  model. Validate the span against the saved evidence and accept recovery
  only on a unique match within that spine item and hash. Otherwise show
  the saved quote and the option to open Contents or choose a new target.
  Printed page/chapter labels are display/citation details. Last place
  and bookmarks are still device-local reader records.

Missing or offline media leaves the item, quote and Library backlink
readable. Show which edition or bytes are needed and offer the existing
locate/restore path where available. Work or edition rename and readable
file moves keep targets stable. Never infer an attachment from its title
or move an anchor to different bytes without approval. Source metadata is
queryable by work/edition/anchor status even when the book is unavailable.
Manuscript citations continue to use their accepted source snapshots.

Review's `CardKey { node, id }` stays tied to the item. A block in two
outlines generates the same cards and a grade applies once. Keep existing
`::`, `:::` and cloze matching and persisted card IDs. An answer that
comes from children uses the item's live child outline order, reading the
first placement per distinct child. A note with competing card text
offers conflict review before grading it; existing review events stay
attached. A deleted item hides its cards from a session and retains events
for restore. Existing grades, rating map and recorded effective times
stay in Loro; rebuild schedules using the existing replay for the installed
version. Form a filtered due set once per revision by joining the complete
query's distinct item IDs to card keys.

Use **Source references for Brain** in
`docs/superpowers/specs/2026-12-11-pdf-reader-and-library-design.md`
from commit `3990d97a` on `sprint/pdf-library-design` when integrating
with the reader work.
[EPUB anchors](2026-12-04-epub-reader-and-side-by-side-design.md#place-bookmarks-and-search) ·
[Library records](../../../crates/grimoire-brain/src/library.rs) ·
[Review identities](../../../crates/grimoire-brain/src/review.rs)

## Export, sync and recovery interfaces

Offer **Export Markdown…** and **Export WrOS library…** from the palette
and menu. Markdown uses one canonical rendered definition per item with
stable anchors, readable filenames with collision handling, and links
for additional placements. Include source citation details, quote text,
fields and connection names in readable form. Walk each canonical item
once to avoid expanding every path through the shared outline. Export
Unfiled and keep unresolved targets readable. The existing asynchronous
readable copy is a derived convenience; explicit export pins a revision
and reports what it finished.

The versioned WrOS export round-trips stable IDs, content, placements and
ordering, edges, schema, queries, source records, tombstones, aliases,
conflicts, editions, card IDs and review history. Stream versioned WrOS
records for interchange. Include full checked authority and causal history
in the same inventory, using the existing checkpoint representation as
a restorable payload. Hash and verify both forms. Include
available source blobs for a complete local transfer and list missing
blobs by hash. Restore to a new directory, validate the inventory and
open independently before activation. Preserve unknown versioned records
and refuse activation when their meaning is needed. New export and
Markdown analysis use temporary destinations and publish complete output.
The derived SQLite view, UI settings, credentials, keys and local reader
positions are outside the export. An explicit export is a local copy of
the writer's data. The existing encrypted backup remains the recovery path.

Expose these boundaries to the later RC36 Drive and recovery-phrase work.

- **Pin and enumerate:** a verified committed generation, library and
  schema identity, causal frontier with pending status, full checkpoint
  and bounded updates after a supplied frontier. Keep pending operations
  and bytes identifiable across a restart. A checkpoint reports its
  durable causal coverage.
- **Validate and import:** report applied, already present, waiting for
  dependencies, unsupported or damaged, with durable applied progress
  distinct from receipt. A repeated identity and identical bytes is
  idempotent. Reused identities with different payloads need explicit
  recovery. Publish committed revisions for the index to catch up.
- **Resolve media:** enumerate required SHA-256 blobs per edition and
  reference, verify supplied bytes before publication and report
  availability independently of the record. A reader can request a
  blob later. Graph records stay useful while bytes are absent.
- **Restore in isolation:** validate a generation and required formats,
  recognize previous backups, open with a fresh writer/peer identity,
  rebuild the index and inspect unresolved references and conflicts
  before activation. Export and restore operate on the existing
  authoritative generation boundary under the publication contract.

Drive transport, encryption, phrase/key lifecycle and phone behavior
belong to their own briefs. No live database or readable copy participates
in the authority interface. Existing Commonplace backup checks and the
project backup path stay in place.

[Backup record contract](../../../os/scripts/wros-backup) ·
[Isolated restore entry point](../../../src/wros_cli.rs)

## Build order

Each row is a one-session brief with a focused test target. Keep the
new graph view gated until its prerequisites and the rollback fixture
pass. Ship the capabilities together in RC36.

| Session | Build | Tests prove |
| --- | --- | --- |
| 1 | Legacy decode, logical identity lift and versioned Loro publication envelope. | Shipped stores open with original IDs, dates, links, aliases, ordering, editions, cards and conflicts. Graph records survive the actual old reader's reopen, edit and checkpoint, with journal-only and checkpoint variants. Interrupted publication cannot split a command. |
| 2 | Placement commands and deterministic replay in the reference model. | Two and three offline writers converge across reordered/duplicate delivery. Shared parents, reorders, cycles, removal versus move or edit, global delete versus edit, Unfiled, restores and Undo preserve identities and variants. Old frozen-member deletions and rollback-time moves remain intelligible. |
| 3 | Plain and named edges, backlinks and recovery. | Parallel edges survive rename, source/target move, delete and restore. Undo affects one edge ID. Conflicting details remain available. Missing endpoints show their ID. |
| 4 | Type and tag hierarchies and memberships. | Multiple types, diamond inheritance, cycle conflicts and tags behave independently, including concurrent membership changes. |
| 5 | Field definitions, validation, preview and diagnostics. | Same names distinguish different IDs. One/many, choice and target-type violations retain values. Essential fields never prevent text saves, and stale previews refresh. |
| 6 | Projection interface, SQLite reads and atomic deltas. | Conformance against reference fixtures covers facts and order, errors, failed transactions and stale cursors. |
| 7 | Bounded history replay and cache generation activation. | Cache loss, concurrent rebuild and save, restart and low-space recovery leave the journal intact. A representative large rebuild keeps the input loop responsive. |
| 8 | Query grammar, validation and simple SQL compilation. | Every legacy query preserves its match behavior. Compound filters, joins, picker-bound ID rename, typed comparisons, conflict diagnostics and invalid syntax or versions match the reference. Injection strings stay data. |
| 9 | Recursive compilation, rule runner and cooperative limits. | Inference, positive cycles, mutually recursive and multi-call rules agree with the reference. Invalid or unsafe negation is rejected. Deadlines, dense traversals, cancellation, temp budgets, row caps and late completions cannot block input or publish authoritative partial results. |
| 10 | Terminal Outline navigation, editing and placement actions. | At 80×24, existing keys and placement actions work, focus returns correctly, and drafts survive save errors and graph changes. |
| 11 | Connection/schema details and the advanced query editor. | Terminal users can create and inspect each connection kind, preview schema changes, resolve conflicts and run or cancel queries. Result rows distinguish item actions from placement actions. |
| 12 | PDF capture and source opening. | Exact edition/hash/page targets survive rename and reflow. Missing media and ambiguous spans leave useful notes. Page-only notes, reattach history, retries, removal and restore produce the right marks. |
| 13 | EPUB capture and source opening. | Point and span anchors survive reflow. Ambiguous quotes and changed bytes require the source recovery flow. A saved capture can be opened when the file returns. |
| 14 | Study adapter and card capture. | Multiple placements or joined queries never duplicate due cards. Child answers and card identities survive edits, old grades replay, and deleted or conflicted cards retain events. |
| 15 | Markdown export and readable copy. | Stable anchors, shared blocks and cyclic links export without expanding every route. Cancellation leaves prior complete output available. |
| 16 | WrOS export, isolated restore and authority boundary for later sync. | A restored bundle reproduces IDs, structures, tombstones, alternatives, queries, sources and card history. Missing blobs, bad inventory, interrupted export and unsupported formats are reported. |
| 17 | Owner-approved graphical treatment and integrated qualification. | Console, Foot and Sway share actions. Write beside Brain keeps drafts, fold state and modal focus. Keyboard-only paths fit small views. Help, key reference, tutorial and release notes describe every shipped action and Go back behavior. |

Use the existing `brain-backup` and `update-goback` VM paths for backup
and rollback, extending their fixtures for the real old/new Brain format
round trip. Exercise capture in `epub-reader` and the PDF reader's VM
coverage as it lands. Cover pane, focus and reopen behavior in
`desk-session`. Run the installed workflow on the HP Stream with the
reader and Write open, including a query timeout and a cold index rebuild.
These are implementation and release checks. This design change itself
has no VM dependency.

## Contracts for parallel sessions

Paths in the table are relative to `crates/grimoire-brain/src/`. Each builder
owns their implementation and tests. A new sibling file under an owned module
keeps SQL, parsing, or replay helpers with their respective implementation.

| Session | Owns | Contract to preserve |
| --- | --- | --- |
| 1 | `graph/mod.rs`, `graph/publication.rs`, `model/legacy.rs`, `loro_store/graph.rs`, `tests/graph_publication.rs` in the Brain crate | v1 record keys and replay, the library and operation namespaces, graph envelope, mirror roles, and one checked publication per command. |
| 2 | `graph/items.rs` and `graph/items/` | `NodeId` and its external strings, one permanent legacy placement per item, shared child lists, and independent item and placement lifecycles. |
| 3 | `graph/edges.rs` and `graph/edges/` | Directed endpoints, stable legacy pair and created edge IDs, causal alternatives, and references to unavailable items. |
| 4 | `graph/taxonomy.rs` and `graph/taxonomy/` | Stable type and tag definitions, separate extension and parentage graphs, observed removal, and the legacy tag's separately identifiable companion type. |
| 5 | `graph/fields.rs` and `graph/fields/` | Existing `FieldId` values, typed equality and ordering, original strings, collection entry IDs, and originating operations. |
| 6 | `graph/projection.rs`, `graph/conformance.rs`, and `graph/projection/sqlite.rs` with its own helpers | Domain reads at a pinned revision, scoped cursors, atomic changes and stamp, and the same sorted facts and errors across implementations. |
| 7 | `graph/projection/rebuild.rs` and its helpers | Rebuild and activation use a pinned journal revision and keep prior generations available to readers. |
| 8 | `graph/query.rs`, `graph/query/parser.rs`, `graph/query/check.rs`, and `graph/query/sql.rs` | Versioned, engine-independent definitions, picker-bound IDs, and every v1 match and ranking rule. |
| 9 | `graph/query/rules.rs`, `graph/query/runner.rs`, and their helpers | The same checked AST and pinned read, with complete or explicitly incomplete, bounded execution. |

Use separate integration test files under the Brain crate's `tests/`: session 2
owns `graph_items.rs`, session 3 `graph_edges.rs`, session 4 `graph_taxonomy.rs`,
session 5 `graph_fields.rs`, session 6 `graph_projection.rs`, session 7
`graph_rebuild.rs`, session 8 `graph_query.rs`, and session 9 `graph_rules.rs`.

The graph envelope lives in `brain-graph-commands-v1` in the same Loro document
as the v1 pages. A command records its library, namespaced operation ID,
explicit causal dependencies, ordered and versioned domain payloads, and the
v1 members published with it. Canonical members still carry meaning in v1.
Mirror members repeat a graph change for Go back. Compatibility-only members
maintain the old forest. Replay applies the canonical graph meaning once and
uses the member mapping to interpret the v1 side. The same clock and device
pair can occur in both namespaces. An ordinary v1 write from Go back has no
member link and observes v1 dependencies only.

The first graph publication assigns the library ID. Coordinate that assignment
before exchanging graph operations from a legacy-only library. Restore keeps
that ID and uses a fresh device ID. The reference lift reads the original
v1 replay and keeps raw legacy queries, field strings, causal alternatives,
and aliases. Legacy edge IDs use the original directed pair, including when
an endpoint resolves through an alias. Legacy choice IDs use the original
label within the field, because v1 choices had no separate identity.

The current full-history lift and staging path serve the reference model and
qualification fixtures. Session 7 supplies the bounded path before normal
graph operation. Domain readers check payload versions before applying a
revision. Go back and checkpoint can carry an unknown graph envelope, and
activation reports it when the graph reader needs its meaning.

Keep edits to `lib.rs`, `loro_store.rs`, `storage.rs`, `model.rs`,
`replica.rs` and `bounded_store.rs` to small hooks. The existing v1 projection,
schema, search, Library and Review modules may forward or share a narrowly
scoped helper when the integrator approves it. When parallel work needs to
change a public contract, wire data, common fixture, or a file another
session owns, send the proposed change and its compatibility effect to the
integrator. The integrator lands the shared contract and gives the same
revision to every affected builder.
