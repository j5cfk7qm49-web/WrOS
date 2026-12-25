DUET REPORT 7

# Job 7: documentation (#275 to #279)

- **Branch:** `duet/docs`, commit `0cc67d9`, from `claude/rc37-editor` at `7cc61d8`. No pull request.
- **Size:** 84 files, 6 commits: one per issue, then one for merging and archiving.
- **Files left alone, as asked:** ROADMAP, `docs/superpowers/`, RELEASE_CHECKLIST, UPSTREAM, SYNC_AND_BACKUP, AGENTS, CLAUDE, CHANGELOG, `assets/help/` and the licence lists.

| Commit | What |
|---|---|
| `4ca821a` (#275) | F12, the dashboard and Home are out of every guide. KEYBOARD_SHORTCUTS keeps only the shortcuts file and its rules |
| `c6b5630` (#276) | NIXOS_BASE states the release and base once, and other pages link to it. Plymouth, sway, the Wayland lock, night light, thin updates and the VM workflow are described as they are |
| `7a0ca30` (#278) | New ARCHITECTURE, checked against the draft. It has `grimoire-book` and `wros-page`, which DUET-DOCS didn't know yet |
| `8fe7cfb` (#277) | New FEATURE_MATRIX and `feature-status.json`: 97 rows, each naming its tests or VM checks |
| `8407948` (#279) | New TESTING, shorter CI, and steps 1 and 5 of NIXOS_QUALIFICATION |
| `0cc67d9` | Merging and archiving (DUET-DOCS section 5) |

## Checks

| Check | Result |
|---|---|
| `python3 tools/check-wros.py` | Passes: 17 required pages (was 18), 97 rows (was 92) |
| `python3 tools/generate-wros-manifests.py` | Runs, and changes two files. See the next heading |
| Links and anchors in README, AGENTS, CLAUDE, `docs/` and `docs/archive/` | No new broken link. 98 were already broken, all in `docs/archive/ARGON_NIXOS_REBASE_2026-11-14.md`, which has paths from the top folder |
| `test_check_wros`, `test_rc_nixpkgs_report`, `test_rc_upstream_report`, `test_line_endings`, `test_vm_workflow` | Pass |
| `test_name_leftovers` | **Fails, and also fails on `claude/rc37-editor` without my changes.** See the next heading |

## Two problems already on `claude/rc37-editor`

1. **The licence inventory is out of date.** On the untouched draft, `generate-wros-manifests.py` rewrites `docs/software-licenses.json` and `os/licenses/RUST-THIRD-PARTY-NOTICES.txt` (tens of thousands of lines), because crates came in since it last ran. I put both files back, since the licence lists are off limits here. Run it on the draft before the merge.
2. **`test_name_leftovers` fails**, so `app-suite` will too. `crates/grimoire-book/src/judge.rs:66-76` names `writingdeck/ledger`, `writingdeck/journal.json` and four more without `.grimoire/` in front, and the test only knows the full form. Either write the full path there, or add a pattern to the test's `KEPT` list. The names themselves are right: they are stored in projects.

## Where I went a different way from DUET-DOCS

- **PINS, JOURNAL, WORKSPACES and EPUB_FOOTNOTES keep a short pointer page.** SYNC_AND_BACKUP links to the first three, and an approved design links to the last. I may not edit those, and check-wros fails on a broken link. Delete the pointers when the links change.
- **RC-FORWARD-DESIGN-NOTES stays.** ROADMAP links to it.
- **PASSAGE_RESTORE and STORY_IDENTITIES stay** until the history page is written.
- **The matrix has no "since" and "help" columns.** check-wros fixes the five columns, and I could only change its document list. The release and help topic are in the detail.
- **"Tested" means that a named test covers it and runs in CI.** Features that are only in the draft say "Implemented", since that branch has no CI run yet. Change them to "Tested" after a green run.
- **Gaps for history and sync** are marked in ARCHITECTURE and FEATURE_MATRIX. The project format has a gap too, because its design isn't approved.
- **Rows that had changed since DUET-DOCS was written:** native DRM and OpenGL are gone, not diagnostic choices (17, 35, 140). PDFs come from Typst (98, 101, 136). nix-vm runs seven checks on each push (107), and there are four workflows (108). `live-graphical` is gone. The night light commands in HARDWARE_CHECKLIST need `claude/rc37-leftovers`, which sends that output to the journal.

## Corrections in files I may not change

| Row | File | Correction |
|---|---|---|
| 2 | `CHANGELOG.md:503` | Up to rc36, wluma's lines go to tty1 and not the journal, so `journalctl -b \| grep wluma` shows nothing |
| 3 | `CHANGELOG.md:506` | On a normal start `journalctl -b -u wros-display` is empty, and that is healthy. Say so |
| 59 | `docs/RELEASE_CHECKLIST.md:34-55` | The Go back test names rc35. Reword for RC37, after the owner's decision in ROADMAP |
| 60 | `docs/RELEASE_CHECKLIST.md:84-87` | "keep the installed rc35" → "keep the previous release" |
| 61 | `docs/RELEASE_CHECKLIST.md` | Missing steps: mark the RC released in ROADMAP, end the notes with the laptop checks, clean up afterwards |
| 104 | `docs/UPSTREAM.md:83`, `CLAUDE.md:82` | `src/app/overlays/bar.rs` → `src/app/overlays/bar/mod.rs` |
| 105 | `docs/UPSTREAM.md:84` | Five-group Settings → six |
| 106 | `docs/UPSTREAM.md` | Already right on the draft |
| 116 | `assets/help/28-wros.md:62` | Five groups → six; Music is missing |
| 117 | `assets/help/28-wros.md:91` | "Accounts → Local accounts" → Settings › Backups and accounts › Local accounts |
| 118 | `assets/help/28-wros.md:3` | "a development foundation, not a complete production OS": the owner's wording. It also repeats the NixOS version |
| 119, 120 | `assets/help/28-wros.md:107, 113`, `17-music.md:22` | Release news for rc32, rc33 and rc36. Remove |
| 121 to 125 | `assets/help/22`, `29`, `31`, `33`, `35` | "Going back to rc35" needs RC36 wording when RC37 ships |
| 129, 130 | `tutorial.json`, lessons 3 and 17 | "novel" → "project". Then run `generate-wros-manifests.py`, which holds its checksum |
| | `AGENTS.md:24, 39`, `docs/ROADMAP.md:14` | Still ask for Strix reviews |

Rows 126 and 127 are done in the draft: no help topic names LibreOffice any more.

**Help that is missing.** The 15 Settings rows in part 2 of DUET-DOCS still have no help, or only a passing mention. I would add the keys of the Library to that list: help 24 has them, and no topic explains the Library itself. Extending the help tests to the rows inside Settings would keep this fixed.

## Wording in the product, for a code change

- `nixos/modules/live.nix:59`: the stick's boot menu says "try it, or install it from the dashboard".
- `flake.nix:2`: the description still says rc25.
- `src/app/shell/pages.rs:26`: "Accessibility and notifications · more controls planned".
- `tools/generate-keyboard-reference.py` prints `**` around bold words and makes a paragraph from every wrapped line.
- `os/scripts/wros-night-light`: the comment above `RUST_LOG` says that wluma's lines go to the journal.
- `os/systemd/wros-boot-splash.service:3` points at `/usr/share/doc/wros/RATATUI_BOOT.md`, which is now in the archive and isn't copied to the laptop. It is a setting and not a comment, so I left it.

## Suggested additions to `tools/check-wros.py`

1. The version in NIXOS_BASE must match `os/VERSION`, and the NixOS version must match `flake.nix`.
2. Every VM check and test file named in `feature-status.json` must exist. I checked all of them this way with a script of my own.
3. Write FEATURE_MATRIX's table from the JSON, so that they can't differ.

## Questions for the owner

1. **The old "Dashboard" place for pins.** Drop it from the code, or keep reading it? I'd keep reading it: old files have it, and it can't be chosen.
2. **RC-FORWARD-DESIGN-NOTES.** Archive it? I'd archive it with the next edit of ROADMAP, which has to change its links.
3. **PDFs.** The draft settles this: Typst makes all of them, so lesson 34 can be finished on the laptop. Nothing to decide, unless Typst is taken out again.
4. **Laptop results in the matrix.** Show them? I'd keep them in HARDWARE_CHECKLIST only, with the date and release, so that the matrix can't go stale.
5. **Strix.** Gone for good? I'd remove it from AGENTS.md and ROADMAP.
6. **Developer pages on the laptop.** All of `docs/*.md` is copied there. I'd copy only what the program or the help names (INSTALLATION, FEATURE_MATRIX, NATIVE_BACKUP) and the licence pages. `nixos/pkgs/licenses.nix` does the copying.

## The owner's answers (25 December 2026)

> 1. I don't have any dashboard pins, we can drop them.
>
> The others look good

They were asked in the chat about five of the six questions above, with these results:
- **Question 1:** drop support for the old "Dashboard" place. This differs from my pick.
- **Question 2:** archive RC-FORWARD-DESIGN-NOTES with the next edit of ROADMAP.
- **Question 4:** keep laptop results in HARDWARE_CHECKLIST only.
- **Question 5:** remove Strix from AGENTS.md and ROADMAP.
- **Question 6:** copy to the laptop only the pages the program or the help names, and the licence pages.

Question 3 was already settled by the draft. All five changes are in files that these jobs may not touch, so none of them has been made here. They are for the RC37 session.

## What I didn't check

- No build, Rust test, Nix check or VM ran. Everything comes from reading the code, except the scripts named above.
- That each named test passes on `claude/rc37-editor`. I checked that each file exists and has tests, and read test names, not every test.
- Wording on a live screen. Menu paths come from the source.
- `docs/archive/` beyond its links, `docs/evidence/`, `site/`, and the long feature pages that DUET-DOCS also left out (FOSS_REUSE, CHALLENGE_LIBRARY, CONTENT_LICENSES, the vision pages, GOOGLE_SIGN_IN_SETUP).
