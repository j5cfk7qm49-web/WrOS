# WrOS, Neon round 29: two test fixes for the new lock screen

## 0. Tools and source

Same sandbox and rules as round 18. Fresh clone of the lock screen's branch (PR #205):

```sh
git clone --branch rc36/lockbuild --single-branch https://github.com/j5cfk7qm49-web/WrOS.git wros29
cd wros29 && git log -1 --format=%H   # must print cc45c22e (prefix)
```

Read `CLAUDE.md` and `AGENTS.md` first. Change only the two VM test files below (and `flake.nix` if
item 2 needs it). Never change the lock itself. Codex checks your work; Claude reviews it.

## 1. The failures (GitHub, read-only)

1. **`wayland-lock` doesn't build.** The test driver's lint refuses the test script:
   `F811 Redefinition of unused 're' from line 216` (the script imports `re` twice, around lines 216
   to 218 of the generated script; the second `import re` is in `nixos/tests/wayland-lock.nix`). Every
   VM test that uses this file fails before it runs. Remove the duplicate import, and check the whole
   script with `ruff check --select F --ignore F821` (extract the `testScript` Python as in round 21).
2. **The new check `wayland-lock-outputs` doesn't evaluate.** nix-ci's evaluate step fails with
   `flake … does not provide attribute 'checks.x86_64-linux.wayland-lock-outputs.drvPath'`, although
   `flake.nix` lists `wayland-lock-outputs = vmTest ./nixos/tests/wayland-lock-outputs.nix;`. That file
   is one line: `args: import ./wayland-lock.nix (args // { twoOutputs = true; })`. Find why it doesn't
   evaluate (compare how `vmTest` calls the other test files, how it passes arguments, and whether
   `wayland-lock.nix` accepts `twoOutputs`). Fix it so
   `nix eval --raw .#checks.x86_64-linux.wayland-lock-outputs.drvPath` works, keeping the test's
   intent: the same lock test with two outputs. If you can't run `nix` in your sandbox, reason it out
   from `flake.nix` and say so plainly; Claude runs it on GitHub.

## What to return

`WrOS-Neon-result-r29.zip` offered as a download here: patches, `NEON_REPORT.md` (each cause, the fix,
what you ran, what you couldn't run). Also paste the report in the chat.
