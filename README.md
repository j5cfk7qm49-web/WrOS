# WrOS — Writer’s OS

WrOS is a NixOS 26.11 system for writing offline. It starts in Grimoire, a
full-screen writing desk with a scene outline, a second editor for notes,
history, and tools for checking and exporting a manuscript. Projects are folders
of Markdown files. Wi-Fi, updates, and optional backups and sync live in
Settings. [Writing features](docs/FEATURE_MATRIX.md) · [Backups and sync](docs/SYNC_AND_BACKUP.md)

## Writing and getting help

Press `Esc` for the menu, `F12` for the WrOS dashboard, `F1` for help, and `F9`
for themes. The dashboard opens the interactive tutorial. Press `d` in the
tutorial to create a separate practice project. The 50 lessons cover writing and
system tasks, including the lid choice, battery warnings, and merge practice.
[Keyboard shortcuts](docs/KEYBOARD_SHORTCUTS.md) · [Tutorial](docs/TUTORIAL.md)

In **read**, use **File › Add an EPUB…** to keep a DRM-free EPUB from the laptop,
a USB stick, or the `WrOS` folder in Google Drive. The copy lives in Commonplace
under a readable author and title. Open it in read to use Contents, book search,
and bookmarks, even in long sections. Press End to go to the last screen of
the section. The graphical desk shows pictures, and the text console
shows captions and descriptions. WrOS remembers your place on this laptop.

Use **File › Review drops…** to check PDFs, EPUBs and audio in
`~/Documents/Library Drop` or `WrOS/Library Drop` on Drive. Keep a local
copy without moving the original. On the graphical desk, press o in a PDF
to switch between the original page and fitted text. Find and bookmark
passages, take notes in Brain, or quote and cite a page in Write.

On the graphical desk, the View menu opens up to four views from Write,
read, Outline and Study. Each project remembers its layout for the connected
screens, including which view is left when you close the others. Use Ctrl-D
to expand one view and bring back the layout. If the screens change while
WrOS applies a layout edit, repeat the edit on the connected desk.
Reader boxes, including EPUB file choices and repair prompts, stay open
through a screen change. WrOS checks the connected screens again when the
box closes. Close the book with Esc to take it out
of the arrangement on screen and keep your reading place.

## Startup and recovery

WrOS starts with Plymouth on an installed system or live USB. Four bars beneath
the W r O S tiles show progress from disk unlock through opening sign-in.
Press `Esc` at the graphical disk prompt for the text password
prompt. The boot menu offers **WrOS (text start)** and **WrOS recovery**.
Sign-in, writing and the live installer use Wayland under sway. **Power › Lock**
opens the WrOS lock screen with a clock and your keyboard layout in your theme.
If the service watching the lock stops, WrOS keeps the desk covered and returns
to sign-in.
Choose **Console session** at sign-in for
the text desk, which also opens if the graphical desk cannot start. On an
installed system, `Ctrl+Alt+F2` opens an authenticated maintenance console.
[Graphical screens](docs/GRAPHICAL_SESSION.md) · [Recovery guide](docs/RC_RESCUE.md)

## Installing and updating

The installation guide covers the UEFI live session, encrypted install, and
disposable VM profile. On an existing installation, open **Settings › Updates
and recovery › Updates** to review a signed update, see its progress and stage it
for restart.
rc14 and rc15 cannot install updates from Settings; follow
[Update an installed system](docs/INSTALLATION.md#update-an-installed-system).
Debian rc13 and earlier require backup, a fresh NixOS install, and restore.
The release checklist records the build, VM qualification and HP Stream checks.
[Installation](docs/INSTALLATION.md) · [Releases](https://github.com/j5cfk7qm49-web/WrOS/releases) · [Release checklist](docs/RELEASE_CHECKLIST.md)

## Building and testing

Use an x86_64 Linux builder with Nix and flakes enabled for the OS. Build the
image with `nix build .#wros-iso`. For a local terminal build of the editor,
run the following with a disposable project or demo directory. Build the reader
helpers alongside the editor. The terminal shows text only. Writing on the page
requires the graphical desk, a running Wayland session with `WROS_SESSION=wayland`
and the `wros-page` helper.

```sh
cargo build --locked --no-default-features --bin wros-epub-picture --bin wros-pdf-reader
cargo build --locked -p wros-page
cargo run --locked --no-default-features -- wros tutorial-demo /path/to/new-demo
cargo run --locked --no-default-features -- /path/to/new-demo
```

The flake defines the NixOS software and VM checks. Run
`nix build .#checks.x86_64-linux.rust-suite .#checks.x86_64-linux.app-suite` (Nix CI
runs every software check) and follow the NixOS qualification guide for the VM
checks.
[Testing](docs/TESTING.md) · [NixOS qualification](docs/NIXOS_QUALIFICATION.md) · [Documentation index](docs/README.md)

## Grimoire and licensing

WrOS builds on GrimoireTUI by Josh King and Catfinity Studios. Copyright (c)
2026 Josh King. The MIT notice and the third-party software and content
notices are retained. [GrimoireTUI](https://grimoiretui.com) · [MIT license](LICENSE) · [Notices](docs/CONTENT_LICENSES.md)
