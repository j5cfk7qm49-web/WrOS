# Testing

What tests WrOS has, when they run and how to run one. The
[feature matrix](FEATURE_MATRIX.md) says which tests cover a feature, and
[CI](CI.md) describes the workflows. Results from earlier milestones are
[in the archive](archive/TESTING_HISTORY.md).

## The layers

1. **Rust tests** sit beside the code and in each crate's `tests/`. They use new
   folders, stand-in clocks and helpers, and a screen kept in memory. Files named
   `*_ui_tests.rs` press the app's real keys and read that screen.
2. **Driven app tests** (`tests/driven.rs`) start the real program in a terminal and,
   once, in its window under sway without a display.
3. **Python tests** (`os/tests/test_*.py`) check the helper scripts, the installer and
   the updater. Those named `*_pty.py` drive the real app in a terminal.
4. **Repository gates** (`tools/nix-gates.sh`) check formatting, kept sources, content,
   these documents, and shell and Python syntax.
5. **VM tests** (`nixos/tests/*.nix`) start WrOS in a virtual machine.
6. **Laptop checks** are done by hand, from [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md).

`flake.nix` lists every check that Nix can run. That list is the one to trust.

## What runs when

| When | What |
|---|---|
| A push to `development`, and every pull request | [nix-ci](../.github/workflows/nix-ci.yml): `python-suite`, `rust-suite`, `rust-suite-no-audio`, `rust-driven-suite`, `app-suite`, `firmware-lists-current`, `firmware-sets`, the repository gates, and a build of the packages and the installed system |
| A push to `development` | [nix-vm](../.github/workflows/nix-vm.yml): `boot-unlock-login`, `wayland-session`, `desk-session`, `wayland-lock`, `brain-backup`, `update-goback`, `update-apply-fails` |
| A push to `development` | [coverage](../.github/workflows/coverage.yml): which lines the tests reach. It never stops a merge |
| By hand, on any branch | nix-vm with the VM tests you name, or `all` |
| Before a release | Every software check and VM test, then the laptop checks. See [NIXOS_QUALIFICATION](NIXOS_QUALIFICATION.md) and [RELEASE_CHECKLIST](RELEASE_CHECKLIST.md) |

nix-ci also evaluates every check, so one that no longer builds its plan fails there,
even when it doesn't run.

## How to run one test

Work as an ordinary user in `nix develop`, or on Linux with the Rust version that
`flake.nix` picks and the ALSA, libdrm, Wayland and libxkbcommon headers.

| Layer | Command |
|---|---|
| One Rust test, by part of its name | `cargo test -p grimoire-core --locked recovery` |
| The app's own tests | `cargo test -p grimoire-tui --no-default-features --locked --bin grimoire corkboard` |
| Commonplace | `cargo test -p grimoire-brain --features qualification --locked` |
| Lints, as CI runs them | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Driven app tests | `WROS_PATH_HELPER_UPDATE=/usr/libexec/wros-update cargo test --no-default-features --features test-driver,pty-qa --test driven --locked` |
| One Python file | `python3 os/tests/test_keyboard.py -v` |
| One terminal test | `GRIMOIRE_BINARY=target/debug/grimoire python3 os/tests/test_pins_pty.py -v` |
| The gates | `nix develop -c bash tools/nix-gates.sh` |
| Any check in `flake.nix` | `nix build -L .#checks.x86_64-linux.wayland-lock` |

- VM tests need `/dev/kvm`.
- `cargo build --locked --no-default-features` makes the program that the terminal tests
  need. Run by hand, they skip when it isn't there. **In the Nix suites a skipped test
  fails the run**, so a missing tool never looks like a pass.
- `python3 tools/nix-python-suite.py --list` prints the few Debian-only tests that the
  suite leaves out, and why.
- Some tests keep what they saw when `WROS_CAPTURE_PTY=1` is set, under
  `build/verification`.
- Never try a real sleep, shutdown, format or console change on the computer you work on.
  Use invented projects, accounts and text.

## The app in a terminal, driven by name

`tests/driven.rs` starts the real `grimoire` program in a terminal of its own. The
[vt100](https://crates.io/crates/vt100) parser reads what it draws, and
[insta](https://insta.rs) keeps snapshots of whole screens in `tests/snapshots/`.

In test builds, the app publishes its Settings and menu rows, and the controls of naming
and deletion boxes, over a private socket. A test can then choose **Backups and
accounts** by name. What is typed in a field, and the writer's text, are never
published. A release build with `test-driver` refuses to compile.

While the screen is locked, the driver publishes one status and no controls. After the
unlock, a test connects again to the same program. The VM tests check the real lock
screen and its password box.

One test runs the real window under sway without a display. A test keyboard sends
Colemak keys and a compose sequence, then saves and checks a practice project. It needs
sway, `wayland-scanner`, a C compiler, and the Wayland and libxkbcommon headers, and
fails without them.

After a change to a screen that you meant, look at the new snapshots with `cargo insta
review`, or run again with `INSTA_UPDATE=always` and read the difference before you
commit.

## VM tests

| Check | What it proves |
|---|---|
| **Start** | |
| `boot-unlock-login` | Plymouth unlocks the encrypted disk, also in Colemak, shows no password, and sign-in follows |
| `boot-seams` | From unlock to sign-in there is no black screen, and a wrong password leaves a readable prompt |
| `start-frames` | The start screens without Plymouth hand over to each other in place |
| `unlock-waits` | The disk password prompt waits as long as the writer does |
| `wayland-seams` | A restart and a shut-down from the desk are clean |
| **Sign-in and the desk** | |
| `wayland-greeter` | Sign-in under sway, with the saved layout, a layout preview that goes back, and the console if sway fails |
| `wayland-session` | The desk starts, rests when idle, keeps unsaved words after a crash, runs night light and automatic brightness, and uses the console after two failed starts |
| `desk-session` | Several views, tabs and desks; focus, restart, killed programs, the lid and sleep |
| `desk-two-screens` | Views move to a second screen and survive its being unplugged |
| `media-keys` | Each press of a playback key counts once |
| `keyboard-preview` | A layout preview on the console goes back after 15 seconds, and Keep keeps it |
| **Lock** | |
| `wayland-lock` | The lock on the desk: password, idle, before sleep, and a lock or compositor that crashes |
| `wayland-lock-outputs` | The lock covers every screen as screens come and go |
| `console-lock` | The lock on the text console, in the same writing program after unlock |
| `console-lock-text` | The same, with the text start |
| `console-lock-vlock` | The same, with vlock in place of WrOS's lock screen |
| **Install and repair** | |
| `install-encrypted` | An offline install onto an encrypted disk, refusing a changed or busy disk |
| `live-session` | The USB stick opens the writing desk, and the installer starts from it |
| `wayland-live` | The same under sway, with a complete install and the console if sway fails |
| `live-rescue` | The stick's rescue repairs an installed system and locks its disk again |
| `recovery-menu` | The recovery menu asks for a password and offers no shell |
| **Firmware and updates** | |
| `firmware-set` | GRUB loads the firmware for each version, also after an update and after Go back |
| `firmware-stick-mountless` | Firmware comes in from a USB stick without mounting it, and a changed file is refused |
| `thin-update` | An online update fetches ordinary packages from the NixOS cache, refuses a changed one and goes on after a stop |
| `update-goback` | A signed update is applied and undone; an older version and a changed bundle are refused |
| `update-apply-fails` | An update that fails leaves the current version running, and the next one can be applied |
| **Writing and reading** | |
| `import-book` | A project comes in from a USB stick and from Drive (a stand-in folder) |
| `book-timeline` | A project's history goes to Drive (a stand-in folder) and comes back on a new laptop |
| `brain-backup` | Commonplace is backed up, encrypted, and restored |
| `mla-paper` | The installed program makes an MLA paper in Word and PDF |
| `epub-reader` | An EPUB from a USB stick is read beside the draft, with its pictures |
| **The system itself** | |
| `helpers-no-fhs` | No installed helper names a program by a path that NixOS doesn't have |

There is no VM test for the PDF reader or Library Drop yet.
[ROADMAP](ROADMAP.md) has them.

Four checks build without a virtual machine beside those that nix-ci names:
`firmware-table`, `no-source-in-closure` (the installed system doesn't carry WrOS's
source) and `initrd-stable` (the early boot image doesn't change with the version
number).

## Screen sizes

A box or a page must work at 80 by 24, 100 by 30, 120 by 40 and 160 by 50 characters.
The terminal tests use these four sizes.

## Evidence levels

Say which of these a claim rests on.

- **Tests and simulated services:** new folders, stand-in clocks, helpers and accounts.
  No hardware and no real account.
- **VM:** a full start under QEMU, with a real kernel, systemd, polkit and screen. It
  says nothing about a real battery, radio, lid or screen.
- **Hardware verified:** one named laptop, one release and a written result, recorded in
  [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md).
- **Account verified:** a real sign-in, and a real restore or round trip. No automated
  test does this.

A test's name isn't a result. Give the commit and the run.

## Other tools

- **PDF and text recognition benchmark:** `nix run .#brain-pdf-ocr-bench -- --help`. It
  measures drawing and recognition of one page on the laptop. The
  [old page](archive/TESTING_HISTORY.md#rc27-library-and-pdfocr) has worked examples.
- **Commonplace benchmark:** `nix build -L .#brain-bench`.
  [Workload and limits](evidence/rc25-brain-bench.md).
- **Counting words and time:** `cargo run -p grimoire-core --no-default-features
  --example accounting_probe --release --locked -- build/NEW-PROBE`.
- **Coverage before and after moving tests:** see [CI](CI.md#coverage).

## What no automated test covers

- Real sleep and waking, Wi-Fi, battery, sound, webcams and screen colours.
- A real Google account, and the live catalogue and music services.
- Losing power at any moment. Tests cut a save off at chosen points instead.
- Long use of a very large project on the HP Stream.
