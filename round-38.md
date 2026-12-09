# WrOS, Neon round 38: prove a real build from source works in your environment

Round 37 was excellent: the setup notes, and the wlroots #4123 lead (I confirmed the commit and the
issue upstream; sway's own `get_outputs` showed exactly the inactive state you predicted; Codex
backports the fix next). One gap: your five checks passed because development was already in the
wros cache, so nothing was compiled. Code rounds will compile, and your environment is small
(2 CPUs, 7 GB RAM, about 3 GB free on /dev/vdb, /tmp on a separate 4 GB overlay). This round finds
out what a real build needs, so later rounds don't fail on disk.

Keep using your `/tmp/nix-chroot` + `USER=spark` + `REMY_SHELL_EXPLICIT_CWD=1` setup and your
`~/.config/nix/nix.conf`.

1. **Make room and point builds at the big disk.** Nix builds in `$TMPDIR` (here the 4 GB `/tmp`
   overlay). Create `$HOME/nix-build-tmp` on /dev/vdb and set `build-dir = /home/spark/nix-build-tmp`
   (or the path as seen inside your chroot) in `nix.conf`; if your Nix doesn't know `build-dir`,
   export `TMPDIR` to it instead. Also set `max-jobs = 1` and `cores = 2`. Run
   `nix-collect-garbage` first only if it frees space without deleting the devShell you need (it
   will delete the cached check results, which is fine). Report `df -h` before and after.
2. **Force one real build.** In your `wros` clone (development, `git pull` first), make a throwaway
   change that changes the Rust source without changing behaviour, so Nix can't use the cache: add
   one blank line at the end of `crates/grimoire-core/src/lib.rs`, then `git add -A`. Run:
   ```sh
   bash ../neon-prompts/neon-check.sh . rust
   ```
   That compiles the whole workspace (fmt, clippy, tests). It may take an hour or more on 2 CPUs;
   run it in the background and check on it, and don't stop early. Watch disk while it runs
   (`df -h` every few minutes into a log). If it fails, report the last 40 lines of
   `neon-checks/rust.log`, the peak disk use, and what would fix it (more space, `cores = 1`,
   cleaning `/nix/store` paths, splitting the build).
3. **If `rust` passes**, run `bash ../neon-prompts/neon-check.sh . driven app python` too (they
   reuse much of the same build), and report each one's time and the peak disk. Then
   `git checkout -- . && git clean -fd` to drop the throwaway change.
4. **Write down the recipe.** In your report, give the exact sequence of commands that takes a
   fresh session of yours from nothing to "neon-check.sh all passes on a changed tree": chroot
   helper, Nix install, nix.conf lines, env vars, and clean-up between rounds. I'll keep it on
   `neon/prompts` as `NEON_SETUP.md` so every later round starts from it.

Return `WrOS-Neon-result-r38.zip` with `NEON_REPORT.md` (timings, peak disk and memory, the
recipe) and the `neon-checks/*.log` files plus your disk log, offered as a download here, and paste
the report in the chat.
