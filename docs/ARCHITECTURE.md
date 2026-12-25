# Architecture

How WrOS is put together, from pressing the power button to writing. For the
release and the versions it is built on, see
[NIXOS_BASE](NIXOS_BASE.md#current-release-and-base). The page this one replaced,
written milestone by milestone, is
[in the archive](archive/ARCHITECTURE_MILESTONES.md).

## What must stay true

- Writing works offline, without an account, a graphics card or administrator rights.
- What the writer typed comes first. No setting, picture, account or background job may
  hold up a save.
- `src/` is kept in step with Grimoire. [UPSTREAM](UPSTREAM.md) says how.
- WrOS is independent. It has no tie to NaNoWriMo.

## From power-on to writing

1. **Start.** GRUB loads the kernel, and systemd runs in the early boot image. Plymouth
   asks for the disk password and shows progress. The text start entry asks in plain
   text instead. (`nixos/modules/boot.nix`, `plymouth.nix`)
2. **Keyboard.** `wros-keyboard` applies the saved layout to the console and writes the
   same layout for sway. (`nixos/modules/session.nix`)
3. **Sign-in.** greetd starts on tty1 and opens sway with `wros-greeter`. PAM checks the
   password. If sway doesn't start, the same program runs on the text console.
4. **Session.** greetd runs `wros-session` as the writer, never as root. It starts sway
   with one program, `grimoire`. After two failed starts it uses the text console and
   says so. (`os/scripts/wros-session`, `nixos/modules/sway.nix`)
5. **Beside the app.** sway also starts swayidle, which turns the screen off after 5
   minutes and locks after 10, and `wros-night-light`, which runs sunsetr and wluma.
6. **Lock.** `wros-session-lock` starts `wros-wayland-locker` and watches it. Sleep waits
   until every screen is covered. On the text console, `wros-lock` runs
   `wros-lock-screen` on tty8.

[GRAPHICAL_SESSION](GRAPHICAL_SESSION.md), [NATIVE_GREETER](NATIVE_GREETER.md) and
[LINUX_SYSTEM_INTEGRATION](LINUX_SYSTEM_INTEGRATION.md) have the details.

## Crates

| Crate | Job |
|---|---|
| `grimoire-tui` (the root) | The app. Also builds `wros-pdf-reader` and `wros-epub-picture` |
| `grimoire-core` | Projects, guarded saves, history, recovery, export, EPUB, checks, sources, goals. It knows nothing of the system |
| `grimoire-book` | A project's one book file |
| `grimoire-brain` | Commonplace: notes, links, types, queries, study cards and editions |
| `grimoire-app` | The service API for the mobile prototype |
| `wros-page` | Lays out and draws the page view with Typst |
| `wros-sys` | Typed system requests, shortcuts, and running the helpers |
| `wros-shell` | Menus, theme and panels shared by the app, sign-in and the installer |
| `wros-wayland` | Windows, bars and the lock surface under sway |
| `wros-graphics` | Draws text cells in Unifont, and draws straight to the screen for start and sign-in when Plymouth or sway isn't there |
| `wros-input` | Reads the keyboard on the text console, in a process of its own |
| `wros-greeter` | Sign-in, and both lock screens |
| `wros-boot` | Start screens for when Plymouth is off |
| `wros-installer` | The installer's screens |
| `wros-media-key` | Volume, brightness and playback keys |
| `crossterm-upstream` | A patched terminal library, kept outside the workspace |

`wros-sys` never receives a project's path or text. `grimoire-core`, `grimoire-book`,
`grimoire-brain` and `grimoire-app` never ask for administrator rights or start a system
service. The app uses both sides.

## Inside the app

- `src/app.rs` and `src/app/` hold the app's state and what each key does. `src/ui.rs`
  and the `draw` files draw it. Drawing starts no program and waits for no disk.
- One process has up to four views: Write, the reader, Outline and Study. They share one
  state. `src/display/desk.rs` gives each its own window, and `src/display/bars.rs` draws
  the bars at the edges of the screen.
- `src/app/documents.rs` and `grimoire-core`'s `documents.rs` make sure that a file has
  one open editor, whichever pane shows it.
- `src/app/overlays/bar/` holds the menu bar, and `src/palette.rs` Find anything.
- Anything slow runs on a thread or in a helper: saves to the book file, checks, search,
  backup, sync, Wi-Fi, updates and page layout.

### Settings pages

`MENU` in `src/app/shell/navigation.rs` is the whole map: each group, and the pages under
it, in order. Group pages, titles and the paths that the tutorial opens are built from
it. To move a page, move its line. Each page builds its own rows in `src/app/shell/`.

- `src/menu_map_ui_tests.rs` checks that every page can be reached by name, has one
  place, and that group pages stay short.
- Settings remembers its place by page name. Keep a retired page in the code, out of
  reach, so that an older saved place can still be read.
- Keep **Battery and power** third under System. The lock test finds it by position.

## Who talks to whom

| From the app to | How | Why it is separate |
|---|---|---|
| sway | sway's socket (`src/display/sway.rs`) | Places the views on the screen |
| `wros-pdf-reader` | A private socket (`src/pdf_reader/`) | PDFium reads files that others made. A system call filter closes off files and the network |
| `wros-epub-picture` | Pipes (`src/epub_image.rs`) | Decodes pictures that others made |
| `wros-page` | Pipes (`src/page_worker/`) | Typst may take a while or use a lot of memory. It gives up files and the network too |
| `wros-night-light` | A socket in the user's runtime folder, one JSON line each way | Night light goes on when the app is busy |
| `wros-backup`, `wros-sync`, `wros-sound`, `wros-ytm` | Child processes, as the writer | They run restic, rclone, Git, the sound mixer and yt-dlp |
| Root helpers | `pkexec` with fixed paths | See the next section |

The PDF, picture and page helpers have a time limit and a size limit on their answers.
A helper that fails costs the writer that one feature, never the editor.

Updates go another way. `wros-update` checks a signed set of packages and prepares it.
On the next restart, `wros-offline-update.service` switches the system. The app reports
when it has started well. After two failed starts, the laptop goes back to the version
before. See [NIXOS_UPDATES](NIXOS_UPDATES.md).

## Where things live

| What | Where |
|---|---|
| A project | A folder of the writer's own, with `project.toml` |
| What WrOS keeps about a project | `.grimoire/` in that folder |
| Pins, goals, journal facts and other project notes | See [PINS](PINS.md), [JOURNAL](JOURNAL.md), [WORKFLOW](WORKFLOW.md) and [WORKSPACES](WORKSPACES.md) |
| Timelines | `~/.local/share/grimoire/sessions/` |
| Commonplace | `~/Documents/Commonplace` |
| The app's settings | `~/.config/grimoire`, `~/.config/wros` and `~/.local/share/grimoire` |
| Keyboard, screen and start choices for the whole laptop | `/etc/wros`, with what start-up needs copied to `/boot/wros-boot` |
| A layout or screen change waiting for Keep | `/run/wros` and `/run/wros-display`, gone after a restart |
| The version and its base | `/etc/wros/version`, `/etc/wros/release` |

A state file has a version number. WrOS refuses to overwrite one that it can't read or
that is newer than it knows, and says so. A guarded save checks that the file is still
the one that was read. It isn't a lock against another program writing at the same
moment.

Commonplace keeps every change in a journal of its own and checks it on disk before it
says "saved". Its search database and its Markdown copies can be thrown away. The next
start builds them again from the journal.

> **To be written once RC37's work on it lands:** where a project's text is kept (the
> project folder and the book file), history, sync between laptops, and the new editor.
> Until then, help topics 11, 21 and 22 and [SYNC_AND_BACKUP](SYNC_AND_BACKUP.md)
> describe what the current release does.

## Security boundaries

- **Signing in.** greetd and PAM check passwords. The app never sees one, except to pass
  on a change of password to the program that makes it.
- **Administrator rights.** There is no root server that takes commands. Each privileged
  job is one program with its own polkit rule: keyboard, screen, start choices, clock,
  lock, copying from a USB stick, the live installer and updates
  (`nixos/modules/polkit.nix`). Each accepts a short fixed list of requests.
- **Changes that could lock the writer out.** A new keyboard layout or screen mode goes
  back by itself after 15 seconds unless the writer chooses Keep. A systemd timer does
  it, so it works even when the app has stopped.
- **Files from elsewhere.** PDFs, EPUB pictures and page layout are handled in helpers
  that can't open files or reach the network.
- **Updates.** A bundle must be signed by a key that WrOS already has.
- **Leaving the laptop.** [API_AND_NETWORK_USE](API_AND_NETWORK_USE.md) lists every
  service WrOS can contact and what asks for it.

## Paths under Nix

Programs and helpers are named in one file per crate: `crates/wros-sys/src/paths.rs`,
`crates/wros-shell/src/paths.rs` and `crates/wros-input/src/paths.rs`. Plain Cargo uses
the paths of an ordinary Linux system. The Nix build sets `WROS_PATH_*` from
[`nixos/pkgs/paths.nix`](../nixos/pkgs/paths.nix).
