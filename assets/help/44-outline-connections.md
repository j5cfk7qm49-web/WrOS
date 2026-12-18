# Connections, types and queries

Your Outline notes can point at each other, carry a type with its own
fields, and be found again by a query. None of it changes your words, and
everything here can be undone or tidied later. The Edit menu has
**Connections**; press `Ctrl-K` and type a name for the rest. See *Outline notes and their
places* for moving notes around.

## Connections

Choose a note and press `c` for **Connections** (or *Edit › Connections*). It
lists every link and relationship the note has, both ways: `←` marks one that
points at this note and `→` one that goes from it.

- `Enter` opens the other note. If that note was deleted or is still on its way
  from another device, `Enter` shows why and how to get it back instead. A
  deleted note can be brought back with `Ctrl-Z` on the device that deleted it,
  as long as deleting it is still your last undoable placement change.
  A note only shows as on its way when the note itself is still coming. Missing
  for any other reason, it shows as missing. Its ID stays on the connection, so
  nothing is lost.
- `I` shows the relationship's details: both notes, why you added it, and,
  if two devices changed it at once, both versions.
- `A` adds a relationship. `Delete` takes one connection away and leaves the
  notes and any other connections between them alone. `Ctrl-Z` brings it back.
  Changes made on another device in the meantime are kept. If another device
  deleted this same connection, `Ctrl-Z` brings it back there too. The row
  then says "two versions".
- `@` still adds a plain link from the list, as before.

If a card draft or a PDF or EPUB source editor is open, Connections waits
and asks you to save or cancel what's open first.
While a Connections panel is open, Outline actions wait until you close
it with `Esc`. If a placement route you open from **Show placements** has
disappeared, the list refreshes so you see the current places.

**Add relationship…** (`A` in Connections, or in `Ctrl-K`) records how two notes relate, like *this
interview supports that claim*. Type the relationship, `>` and the other
note's title, such as `supports > Remote work helps focus`. Use `<` to turn
it round: `supports < Survey of 400 writers` means the survey supports this
note. Add `|` and a few words to say why. You can add the same kind twice
between two notes; each one is its own connection.

## Types and fields

**Add type…** (in `Ctrl-K`) gives the chosen note a type, like *Interview*. A note can
have more than one. A name you haven't used before makes a new page for that
type.

**Types and fields** (in `Ctrl-K`) shows the note's types and every field they give
it. `Enter` fills in the chosen field. `T` adds another type. `F` adds a field
to a type: type `Interview / Interview date = date!`. The kinds are text,
number, date and url, and `!` makes the field essential. A field you add here
starts out shown.

You can save a quick note without its essential values. **Incomplete items**
(in `Ctrl-K`) lists every note still missing one, and `Enter` opens it to fill in.

`P` on a field limits it to a few permitted values, separated by commas.
First you see every note it touches and which values wouldn't fit. Those
values are kept as you wrote them and flagged, never changed. `Enter` saves
the change and `Esc` leaves it. If your notes changed while you looked, the
Outline asks you to look again before saving.

## Conflicts

If two devices change the same value before they sync, both versions are
kept. **Conflicts** (in `Ctrl-K`) lists them, one row for each version. Choose the
one to keep and press `Enter`. A version written since you looked stays open
for next time.

## Queries

**Edit query…** (in `Ctrl-K`) opens a box for a query that joins types, fields and
relationships, such as

`return (?i) where type(?i, @Interview), incomplete(?i).`

`Enter` runs it. Name a note, type, field or relationship with `@`, and put a
name with spaces in quotes, like `@"Interview date"`. A long query runs in the
background, and `Esc` stops it. A stopped or timed-out query keeps its words
so you can change it and run it again.

Pasting works inside Connections prompts and in the query box while it is
idle, turning line breaks and tabs into spaces. Paste is ignored while a
query is running.

Results are notes. `↓` moves into them, `Enter` opens one, and `I` (or
**Show placements** in `Ctrl-K`) shows every place it sits in the Outline. `↑` from
the first result goes back to the query. `/` still searches by phrase, `#tag`
or `field=value` the quick way.
