DUET REPORT 23

# The phone app and the desktop app: one plan

Written from `claude/rc37-draft` at `74b45979`. Nothing was built and the roadmap isn't changed. Where I say that something compiles, I ran the compiler's check on a copy, and nothing more: no app was started on a phone or on Windows.

## In short

- **They are two different jobs.** The phone app is small: read, and send a note to Brain. The desktop app has to become all of WrOS.
- **WrOS's own app is closer to Windows than I expected.** Three small places stop it from compiling there. About 34,000 lines, most of them the PDF and EPUB readers and the desk, are for Linux only and are left out.
- **My pick for the phone:** keep the shell in `apps/mobile`, and give it new screens that only read and take notes.
- **My pick for the desktop:** WrOS's own app in its own window first, and a decision about its look after two mock-ups.
- **My order:** RC37 out, then the phone, then two computers in WrOS itself, then the desktop app.
- Alan has eight things to decide. My pick stands beside each.

## What there is today

- **`apps/mobile`** is still Grimoire's: its name, its app ID (`ai.joshking.grimoire`) and version 0.10.1. It's a Tauri app for Android with one hand-written page of 1,248 lines, over the 1,447 lines of `crates/grimoire-app`. It opens scenes from project folders, edits them, and keeps drafts and conflicts. It knows nothing of Brain, of Drive or of the project file, and no workflow builds it.
- **Google Drive** is reached through three Python programs in `os/scripts` (4,784 lines) and rclone. Neither runs inside a phone app.
- **The copy on Drive** has one door in the code, `Shelf` in `grimoire-copy`: list, put, get, delete. Whoever writes those four for another device can use the rest as it is.
- **Two computers with one project** is written and tested in `grimoire-book`, and the app doesn't call it yet. Report 16 found four ways to lose words in it. Fixes have come since, and a second hunt is under way (`duet/book-runs-2`).

## What both can share

| | Where it is | Phone | Desktop |
|---|---|---|---|
| **Project file** | `grimoire-book`, compiles for Android and Windows | Reads it, never writes | All of it |
| **Copy on Drive** | `grimoire-copy`, compiles for Windows. Not tried for Android | Needs a new `Shelf` | Needs a new `Shelf`, the same one |
| **Two devices** | `judge` in `grimoire-book` | Not needed if it only reads and adds notes | Needed on the first day |
| **Notes** | `grimoire-brain` compiles for Android, and with its database for Windows. The filing of media is for Linux only | Sends new notes, reads some | All of it |
| **Settings** | A file in `grimoire-core`, which knows the folders of Windows and lets a phone name its own | Its own | Theme, goals and typing shared. Layout, sizes and sound per device |

**The new part that both need is small:** a `Shelf` that talks to Google Drive from Rust, without Python and rclone.

**Notes from the phone need no merging.** Each one is a small file of its own in a folder on Drive, with an ID and a time. WrOS takes it into Today in Brain, and removes it there. A note that arrives twice has the same ID and is taken in once.

## What has to be decided first

1. **Who is it for?** Only Alan, some testers, or everybody. *My pick: only Alan at first.* Then no store is needed. Google has begun to ask for verified developers for apps from outside its store too, in four countries since September, and plans it everywhere in 2027. A free account for up to 20 devices is announced, and installing by cable stays possible.
2. **May the phone write in the manuscript?** *My pick: no, not in the first version.* It takes away drafts, conflicts and most of what can go wrong. The drafts of issue 322 are then only a leftover: show each one once, and offer to send it to Brain as a note.
3. **How much of Drive may it see?** WrOS asks for all of Drive. There is also a permission for only the app's own files, and `wros-link.py` knows it. Google calls the first kind restricted and checks an app before the public can use it. The second isn't. *My pick: only its own files.* To try before anything else: whether the phone then sees what the laptop put there. I couldn't check that.
4. **Is it all right that Drive isn't encrypted?** Decided for RC37. *My pick: fine while it's Alan's own Drive, and the recovery phrase comes before anybody else gets an app.* The phone would then have to ask for the phrase too.
5. **What may change on Drive?** Once two programs read the copy, WrOS can't change its form freely. The project copies carry a number for their form already, and a newer one is refused. *My pick: a page that describes the form, a few small copies kept as tests, and a word to the writer ("update the app") instead of only refusing, before the first app reads it.*
6. **The look of the desktop app.** Letters in a grid can have the colors, borders, menus and pixel fonts of Mac OS 9, but not free shapes or smooth type everywhere. *My pick: two mock-ups of the same screen, one in letters and one free, and Alan chooses.*
7. **Must a screen reader work?** The vision asks for accessible controls. A window drawn in letters says nothing to a screen reader unless somebody builds that. *My pick: decide it together with the look, because it can decide it.*
8. **Name and app ID.** An app ID can't be changed later without making it another app, with an empty place for its files. *My pick: WrOS's own name and ID before the first install.*

## Three ways to build them

### A. Each gets what fits it (my pick)

The phone keeps the Tauri shell with new screens. The desktop gets WrOS's own app in a window: the same code, drawn in letters into a window instead of Sway's desk.

- **To build:** for the phone, about six screens (projects, chapters, reading, new note, sent notes, settings). For the desktop, a window that draws and takes keys and the mouse, a way to Drive, and what's Linux-only today: the PDF reader (11,000 lines of screens and 4,700 behind them), the EPUB reader (5,800), and tiling, which Sway does now.
- **Against it:** the look is limited, and so are screen readers and typing Chinese with the system's own input window, which has to be built.

### B. One new app for phone and desktop

One set of web screens in Tauri for Android, Windows, and later macOS and Linux. The Rust below is shared.

- **To build:** every screen of WrOS again. That's what about 160,000 lines in `src/` do today, without the test files. First `App` has to come apart, and that goes further than steps 4 and 6 of report 13.
- **For it:** free in its look, screen readers work, and phone and desktop look alike. But a phone and a tiling desk share few screens, so the gain is smaller than it sounds.

### C. A native app for each

Kotlin on the phone, a toolkit such as Slint on the desktop, both over the Rust core.

- **To build:** as much as B for the desktop, and the phone from nothing.
- **For it:** the best behavior on each system. I'd only take it if B's web view turned out too slow.

### What each costs to keep alive

| | Phone | Desktop | A new feature in WrOS is made |
|---|---|---|---|
| **A** | Small: a few screens, and Tauri's own updates (one in November, one in December) | Medium: the window, the input, two readers | Once |
| **B** | Small, the same | Large: all screens | Twice |
| **C** | Medium, in another language | Large: all screens | Twice, and three times if the phone has it |

All three also need, for as long as they live: a build in CI for each system, a signature for Windows, new versions of Android and Windows, and Alan trying each release on a real phone and a real Windows computer. None of the tests here can do that last part.

## The order I'd go in

1. **RC37 goes out.** Nothing here should hold it up.
2. **The form on Drive gets its page and its test copies.** Small, and everything else stands on it.
3. **A small trial for the desktop:** the three places are fixed, and WrOS's app starts in a Windows terminal with a made-up project. It shows early whether way A holds.
4. **The phone, reading.** Projects from Drive, offline once they're there, with the place where Alan stopped.
5. **The phone, quick notes** into Brain's Today, also written offline and sent later.
6. **Two computers in WrOS itself:** what's left of report 16's faults, the question screen, the device list. A Windows computer is a second computer, so the desktop app can't be used for real work before this.
7. **The two mock-ups,** and Alan's choice of the look. If it's the free look, way B begins here.
8. **The desktop app as release candidates:** writing and projects, then Brain, then Library and the readers, then the rest until it has all of WrOS. macOS and Linux after that.

"Both devices online at once" stays parked. Nothing above needs it.

## What I didn't check

- No app was started on Android or Windows, and nothing was linked into a program. The check on Windows was without music.
- `grimoire-copy` on Android, because its database needs Google's C compiler there.
- Which of report 16's faults the draft already has fixed.
- What a signature for Windows costs, and how the readers' PDF library behaves there.

Facts from outside, read on 29 and 30 December: [Drive permissions](https://developers.google.com/workspace/drive/api/guides/api-specific-auth), [Android developer verification](https://android-developers.googleblog.com/2026/06/android-developer-verification.html), [Tauri versions](https://v2.tauri.app/release/tauri/), [Slint](https://docs.rs/crate/slint/1.19.1).
