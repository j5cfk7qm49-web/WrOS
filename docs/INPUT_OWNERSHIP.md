# Keyboard input

On the graphical desk, which is the default, keys come to the app's windows from
sway. Everything below about a separate reader is for the text console and other
terminals.

In a terminal, the editor reads events through an unprivileged child
process. It re-executes the same installed binary in a private mode before any
project, configuration, rescue or `App` initialization. There is no companion
executable to find or install. The independent MIT `wros-input` crate has no
editor, manuscript, authentication or system-service dependency.

The parser needs a process boundary because crossterm can retain an incomplete
escape sequence or bracketed paste internally. Pausing a thread and draining
complete events cannot discard that private partial state. See crossterm's
[read/poll contract](https://docs.rs/crossterm/0.29.0/crossterm/event/index.html).
The terminal child keeps its existing blocking read while idle.

## Terminal read readiness

The pinned Crossterm parser could leave bytes unread after a large raw input
burst. The retained patch remembers readability between returned events and
checks for remaining bytes before waiting again. It preserves descriptor flags
and the existing event parser. Closed input or a read error ends the reader.
[Patch and upstream notice](../os/config/terminal/README.md)

The terminal tests cover ASCII and Unicode at read boundaries, long masked
password fields, and typeahead after submission. The backend fixture also
checks whitespace and literal backslashes in a hidden field.
[Terminal read evidence](archive/TERMINAL_INPUT.md)

## Handoff contract

`Input::pause()` stops delivery and discards its bounded pending queue, retires
and reaps the reader, joins its pipe-decoding thread and flushes kernel terminal
typeahead. The terminal parser is killed. Only then does pause return an opaque, single-use
`Paused` proof. Process exit discards complete and partial parser state, including
an unfinished paste or compose sequence. Failure produces no proof and no automatic
restart. Dropping the proof keeps input paused.

An independent terminal owner must finish and exit before
`Input::resume(proof)`. Resume verifies the owner/epoch, flushes kernel typeahead
again, and starts a fresh parser process with an acknowledged startup. A bad
proof, failed flush or failed startup cannot resume editing. The controller
stays on its original thread, enforced by the type, because Linux's parent-death
signal is attached to the spawning thread.

The worker verifies its parent after arming `PR_SET_PDEATHSIG(SIGKILL)`, so an
editor crash cannot leave an orphan reader consuming a subsequent login. It
refuses root, disables core dumps/dumpability, uses fixed environment and argv,
and owns no manuscript state. Queue payloads and framing buffers are wiped
when discarded. This does not claim resistance to privileged memory access or
all allocator copies.

The private pipe uses bounded little-endian frames with a 2 MiB limit checked
before body allocation and a 32-event channel with backpressure. Startup
version/PID/UID are checked. Malformed/disconnected/oversized input yields fixed
errors without raw event contents. An oversized paste is rejected; prior edits
are saved before the editor exits. Ordinary reader failure follows the existing
save/rescue path for both buffers. No typing is silently truncated into a
different paste.

## Scope and acceptance

This supplies the editor's reader-retirement primitive. Authentication, protected
VT ownership and the lock-ready acknowledgment before suspend belong to the
independent maintained locker described in [LOCK_AND_POWER](LOCK_AND_POWER.md#the-lock-on-the-text-console).
The editor receives no credential events.

The main-thread controller also stops editor rendering and all terminal/cursor
queries while another owner is active. The proof describes this input reader's
retirement; it does not manage Ratatui or prevent unrelated processes from
opening a terminal. A background locker started while the normal editor loop
continues is not a completed handoff.

Tests use new unprivileged private PTYs, never the host terminal. The standalone
ownership fixture exercises a partial paste already consumed by the old parser,
reader reaping, a distinct test reader, stale typeahead on return, a full queue,
proof drop, editor-parent SIGKILL, and flush/startup failure. It simulates input
ownership, not authentication. Actual editor PTYs verify both dirty buffers are
saved on reader death, parent death leaves no executable reader, and private
reader mode does not create a project in an invalid context. Existing four-size
settings/cursor/undo/restart tests cover normal event routing. Results from Debian
builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#terminal-input-reader).

## Super

On the graphical desk, Super+1 to Super+4 switch views. A tap of Super on its own (press and release with no
other key between) arrives as one `KeyCode::Modifier(LeftSuper)`
press, sent on the release. The app opens Find anything with the menu bar
for it. Super held with any other key does nothing: Super isn't a second Ctrl, and
a chord never types its letter into the page. The
console cannot see Super; there, Ctrl+K is the way into Find anything.
