DUET REPORT 15

# Which open issues RC37 settles

A report only: no code was changed and nothing was written on the issues. I read every open issue except #268 to #286, with its comments: 32 issues. Then I looked for each one in the code and in `CHANGELOG.md` on `claude/rc37-draft` at 3b142488. "RC36" is the tag `v0.1.0-rc36`.

## In short

| State | Issues | How many |
| --- | --- | --: |
| **Already right in RC36** | #289, #243, #204, #200, #199, #198, #197, #195, #190, #184, #183, #178, #177, #169, #29 | 15 |
| **Settled by RC37** | #313, #298, #297, #296, #201, #196, #193 | 7 |
| **Partly** | #202, #173, #163, #122, #10, #5 | 6 |
| **Still open** | #291, #172, #170, #12 | 4 |

"Already right" and "settled" mean that the code does it and a test covers it, or that I found the code where no test is named. Only the laptop can confirm them, and the last column of each table says how.

**Two VM tests fail on this draft.** They matter for some rows below, and they come first.

## Two VM tests that fail on the draft

[Run 51960334245](https://github.com/j5cfk7qm49-web/WrOS/actions/runs/51960334245) on 3b142488: nine VM tests pass, `desk-session` and `desk-two-screens` fail.

1. **`desk-session`: the right password is refused just after waking.** This is the test's last step, for #298. The laptop had slept with the lid shut. The test opened the lid and typed the password about a third of a second after the kernel said it was awake, and the lock screen answered "password rejected". The same password works everywhere else in the test, where it's typed later. I think the first key was lost, but the log doesn't show it. A writer who types straight after opening the lid could see this too. The steps for #243 and #289, and the first half of #298, pass earlier in the same run.
2. **`desk-two-screens`: no view has the keyboard.** The screen with the keyboard was unplugged. The view that's left is on the right screen, but nothing takes keys. Two screens are new in RC37 and none of the issues below is about them.

`boot-unlock-login`, `wayland-greeter`, `wayland-lock` and the update tests weren't in that run. They cover sign-in, the lock and updates (#193, #195, #196, #198, #200), so they're still to do on the draft.

## Settled by RC37

| Issue | What shows it | What to try on the laptop |
| --- | --- | --- |
| **#313** A footnote on the wrong page, or a lost line | 4749cf85 and 63ab864b. `crates/grimoire-core/src/export/noted.rs`. `os/tests/test_footnote_pages.py` and `test_printed_words.py` read real PDFs back. They pass on the draft (‡) | Export an essay with a few footnotes as PDF, one of them long and in a quotation. Each note should start on its number's page |
| **#298** Nothing said when sleep fails | 512f7d7e. `src/app/wros/power.rs:468` and `:545` ("The laptop didn't sleep. It stayed on, and locked."). `nixos/tests/desk-session.nix:651` refuses a sleep on purpose. The 13 lid and sleep tests pass on the draft (‡) | Hard to make happen by hand. Choose Sleep, wake it, wait a moment and unlock: it should say nothing about sleep. Then do it again and type the password at once (see above) |
| **#297** The menu highlight trails the pointer | 1851ecf9 (#300). `src/main.rs:1285`. The tests for waiting moves pass on the draft (‡) | Open a menu and move the pointer up and down it quickly. The highlight should keep up |
| **#296** Closing a terminal skips the last Drive sync | 512f7d7e. `src/main.rs:2088`, `src/shutdown.rs`. `tests/driven.rs:684` passes on the draft (‡) | This is for WrOS in a terminal window, not for the laptop's desk. On a computer with Drive sync: type, close the window at once, wait a minute and look at the file on Drive |
| **#196** Blue fill at sign-in | 8dde1712 (#299): the window was cleared to navy, and is cleared to black now. The test is at `crates/wros-wayland/src/tests.rs:560` | Restart and watch sign-in from its first moment. Then Sleep, wake and unlock. Nothing should be blue |
| **#201** The whole screen looks blue | The same commit. The two earlier causes went in RC35 (d1d5dbee) and RC36 (c29930f0) | As #196, once with Night light on and once with it off. With it on, the screen should look warm |
| **#193** The sign-in logo looks heavy | RC36 made it outlines (2b686d1c), RC37 makes it the size it was meant to be (512f7d7e). `crates/wros-greeter/src/lib.rs:474` | Look at sign-in and at the lock screen. This one is your taste |

## Already right in RC36

RC37 keeps all of these. Where the owner has already said on the issue what is left, I say the same.

| Issue | What shows it | What to try on the laptop |
| --- | --- | --- |
| **#289** Closing the lid while locked doesn't sleep | 9daec0e4 (#290). `src/app/wros/power.rs:468`. `nixos/tests/desk-session.nix:611`, passes on the draft | Lock, close the lid: it sleeps. Open it, don't unlock, close it again: it sleeps again |
| **#243** Writing comes back before the unlock | af6fd3d4 (#287, #288). `src/console_lock.rs:312` and `:360`. `desk-session.nix:606`, passes on the draft | Sleep, wake, unlock. The writing shows only after the password |
| **#204** Drive misses an edit made just before switching projects | 3064103a. `src/app/backup.rs:468`. `src/shell_ui_tests.rs:2284` and four more, which pass on the draft (‡). So does the VM test `book-timeline` | Edit while Drive is syncing, switch projects, then look at that scene on Drive |
| **#200** The lock screen looks wrong | d1a705b5 (#205). `crates/wros-greeter/src/lib.rs:448` | Lock with Caps Lock on. A wrong password, then the right one. Again with a second display |
| **#199** 90% CPU under sway | RC35, 42d9f122. `nixos/tests/wayland-session.nix:95` allows one second of CPU in 20 idle seconds, passes on the draft | Write for a while, lock, unlock. Typing should stay quick. If RC36 has been fine since you installed it, this can close |
| **#198** The update download stalls | e6eeff39. `nixos/scripts/wros-update-engine.py:2704` (up to four files at once) | Only the update from RC36 to RC37 can show it. If it stalls: `journalctl -b | grep wros-update-download` shows each file's time |
| **#197** The bar's clock icon | RC35, 10605b72. A test at `src/display/backend.rs:1089` | Look at the bar: the clock icon and the W r O S tiles are there |
| **#195** Sign-in ignores Colemak | RC35, 3fa48f32. `nixos/tests/wayland-greeter.nix:87` | Sign in with Colemak without pressing F2. Then type on tty2 (Ctrl-Alt-F2) |
| **#190** Views side by side | 902a36e9 (#242). `src/app/layout.rs`. RC37 adds tabs, stacks, four desks and a second screen | Pair Write with read, switch with Super+1 and Super+2, drag the divider, Ctrl-D and back |
| **#184** Bar controls look clickable | RC34, 31c9f83b. `src/app/overlays/bar/info.rs:143` | Can a new writer see that Wi-Fi, sound, battery and clock can be clicked? |
| **#183** The segmented progress bar | RC34, 9cc79320. `src/app/overlays/bar/progress.rs:19` (12% of the width, 10 to 24 pieces) | Look at the lower bar |
| **#178** Start-up design | RC34, 1aa3ed93, and RC36's four bars (#194). `nixos/plymouth/wros.script.in`. The start-up sound was a "maybe" and isn't built | Watch a cold start. If you don't want the sound, this can close |
| **#177** Automatic brightness after wluma | RC34 and RC35 use wluma itself, f6c2a5fe. `nixos/tests/wayland-session.nix:133` checks it without the camera, passes on the draft | Automatic brightness without the camera: open a bright page, then a dark one. The camera's fault is #202, so this can close by itself |
| **#169** Thin updates | RC23, afae6719. The mirrors were dropped, as the issue says. RC33 to RC36 were all released as thin updates | Nothing: the laptop has taken thin updates. The goal of "tens of MB" isn't reached (RC36's own part is 291 MiB) |
| **#29** Browsing Google Drive | RC9 to RC12, 0d570ee3 and fef6ff63. `src/app/shell/navigation.rs:102` | *Settings › Backups and accounts › Google Drive › Your Drive files*: walk into a folder, copy a project here and open it |

## Partly

| Issue | Done | What's left | What to try on the laptop |
| --- | --- | --- | --- |
| **#202** Camera brightness never changes | Without the camera it works since RC35. RC37 sends wluma's lines to the journal (`nixos/modules/sway.nix:69`) and corrects the changelog | **The fault itself.** Nobody knows yet why the camera gives the same room level. No commit in RC37 is about it | Turn the camera on. Change the brightness by hand once with the camera covered and once in bright light. Then `journalctl -b -t wros-night-light` should show a `Learning` line for each, with its room level |
| **#173** Better night light | Sunrise and sunset, warmth by day, the lock screen, brightness in the battery panel | A night light switch in the battery panel: it only opens the settings (`assets/help/28-wros.md:272`). Each change still asks *Keep* within 15 seconds (`assets/help/23-settings.md:14`). No slow fade (`os/scripts/wros-night-light:183`). The text console has one fixed warmth | Look at the battery panel and say whether you still want the switch there |
| **#163** More starting shapes | RC37 adds Poetry, Memoir, Non-fiction and Article to Novel, Short story, Essay and Blank. `crates/grimoire-core/src/project.rs:1873` | Shapes as files that need no code, groups in the list, targets in poems, lines and stanzas counted, export settings per shape, and the rest of the list (novella, chapbook, paper, thesis, speech). Poems need `>` before each line to keep line breaks | *File › New project…*: start a Poetry project, write a poem, export it as PDF |
| **#122** Spotify and YouTube Music players | YouTube Music, since RC20 | Spotify, which is #170. That leaves nothing of its own here | Play a song from YouTube Music |
| **#10** Backup and sync with Drive | Encrypted backups that are checked, sync that keeps both versions, and RC37's complete copy on Drive | Two checks that only you can make: how long a backup's check takes, and a scene edited in Google Docs on the iPhone and brought back | *Back up now*, and note the time. Then the round trip in `docs/SYNC_AND_BACKUP.md:109` with a practice project |
| **#5** Signed updates, going back, recovery | Signed updates, going back by hand and by itself, the recovery menu. `nixos/tests/update-goback.nix`, `update-apply-fails.nix`, `recovery-menu.nix` | The recovery menu on the laptop, and a decision (below). I can't tell whether the "complete source, notices and SBOM" in the first text is done | `docs/HARDWARE_CHECKLIST.md` part 7: tap Esc as the HP logo goes, **WrOS recovery**, *Show what happened*, *Continue to the normal login* |

## Still open

| Issue | What shows it | What to try |
| --- | --- | --- |
| **#291** Graph cache findings | `crates/grimoire-brain/src/graph/projection/` is the same on the draft as in RC36. All ten points are fixed in the draft pull requests #303 and #304, which aren't merged | Nothing. The app doesn't use this code yet |
| **#172** Bluetooth headphones | No Bluetooth service and no Settings page. Only the firmware list knows it (`nixos/modules/firmware.nix:26`). `docs/ROADMAP.md:41` says Later | Nothing yet |
| **#170** Spotify | "not available yet" (`src/music_view.rs:70`). `docs/ROADMAP.md:134` says research first | Nothing yet |
| **#12** Story Spark review | `docs/evidence/rc11-spark-screening.md` still asks for a person's review. The two pairs it names are still in the corpus | Nothing on the laptop. A person has to read them |

## What I didn't check

- Nothing was tried on a laptop, with a real Google account, a camera or a second display.
- For the rows that name a VM test I read GitHub's results. I didn't run VM tests.
- (‡) I ran these tests from the draft on a cloud machine, and not the whole suite. The four usual checks weren't run for this job.

## Questions for the owner

1. **#5:** updates are signed by hand, and a signature lasts at most 30 days. A weekly check opens an issue when fewer than 10 days are left (`docs/RELEASE_CHECKLIST.md:115`). Is that enough, or should GitHub sign again by itself, with a key of its own? My pick: it's enough. Then #5 waits only for the recovery menu.
2. **#122 and #170:** only Spotify is left in both. My pick: close #122 and keep #170.
3. **#163:** should the rest stay in this issue, or go in a new one with only what's left? My pick: a new one, so that RC37 can close this one.
