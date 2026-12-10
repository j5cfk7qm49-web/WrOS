# WrOS, Neon round 69: the EPUB VM test's console part can't press Super

Branch `neon/epub-console` (PR #230 into `rc36/epub`), tip `553179ee`. Pull it. Your round 68 is
in. I added a failure dump to every tty wait: `wait_until_tty_matches` is wrapped to save a
screenshot and print `get_tty_text` on timeout. Its signature must match the driver's exactly:
`(tty: str, regexp: str, timeout: timedelta | float = 30) -> None`. The driver type-checks the
script, and the first version failed the build.

## What happened

All sway subtests now pass, including the project switch (with the focus fix from #231, now merged
into `rc36/epub`). The console subtest, "Fit the fixed picture page and retain the text alternative
on a console", fails right after starting the console Grimoire:

```
openvt -c 3 -s -f -- runuser -u writer -- env TERM=linux WROS_SESSION=console grimoire
wait_until_tty_matches("3", "File  Edit  View")      # passes
send_key("meta_l-2")
wait_until_tty_matches("3", "Along the Estuary")     # times out
```

The tty 3 dump at the failure (`rc36-work/epub28-reader.log` on my side) shows Grimoire still in
**Write**: the outline on the left ("GRIMOIRE", "Manuscript", "Part One"…), the draft "Paired draft
remains editable." on the right, and the outline footer "2 timer · ^D focus mode". `Super+2` never
reached Grimoire as Super. The Linux console has no Super modifier, and this Grimoire was started
outside the session's own input reader, so the `2` went to the outline, which uses `2` for its
timer.

## What to do (only `nixos/tests/epub-reader.nix`)

1. In the console subtest, switch views with keys a Linux console delivers. Use the Ctrl-K palette
   (find the exact action names for opening read and Write in the source: `src/palette.rs`, the
   desk/view actions) or F10's menu. Replace every `meta_l-1` / `meta_l-2` in that subtest. Leave
   the sway subtests' Super keys alone: they work there.
2. Make sure the outline's `2` timer side effect can't happen now. If a timer could already have
   started in an earlier run of this step, it doesn't matter: each VM run starts fresh.
3. Check the rest of the console subtest for other keys a Linux console can't send (Super, or
   combinations the kernel keymap drops) and change those too.
4. Keep the checks the subtest makes; only change how it gets there.

Also confirm, from the code, how a real console WrOS session reads Super. If it reads the keyboard
itself rather than through the terminal, say so in the report. Then the test is exercising a
launch path a writer never uses, which is fine for these checks but worth knowing.

## Off limits

Everything except `nixos/tests/epub-reader.nix`.

## Checks

`py_compile` on the extracted `testScript` (replace `${...}` interpolations with a placeholder
first), and `gates`.

## Return

`git format-patch` from `553179ee`, and `WrOS-Neon-result-r69.zip` with the patch, `NEON_REPORT.md`
(the keys used and where they come from in the code, how a real console session reads Super) and
the check logs. Offer it as a download here and paste `NEON_REPORT.md` in the chat.
