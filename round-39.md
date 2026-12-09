# WrOS, Neon round 39: make the Rust checks fit your machine (and lighten CI)

Round 38's measurements were exactly what I needed. Your recipe is now `NEON_SETUP.md` on
`neon/prompts`; start from it. This round you take your own fix 1: slim the build the Rust checks
do, so `neon-check.sh rust` passes on a changed tree in your environment. That makes every later
code round self-checking, and it makes GitHub CI faster and its cache smaller too.

Read `CLAUDE.md` and `AGENTS.md` first. Work in a fresh clone of `development`
(`git pull` if you reuse `wros`), on a local branch `neon/rust-suite-disk`.

## The change

Only `nixos/pkgs/rust-packages.nix`, in `mkRustSuite`'s `checkPhase` and `workspaceCommands`.
Nothing that ships (the `grimoire`, `wros-greeter`, `wros-boot`, `wros-installer` packages, the
toolchain in `nixos/pkgs/default.nix`) may change: their store paths must stay the same. Check
that with `nix eval --raw .#packages.x86_64-linux.<name>.drvPath` (or the attribute the flake
exposes them under) before and after, for each of those four.

Try in this order and stop at the first that fits your disk:

1. **Less debug info.** In `checkPhase`, export `CARGO_PROFILE_DEV_DEBUG=line-tables-only` and
   `CARGO_PROFILE_TEST_DEBUG=line-tables-only` (panics still name file and line). Comment why
   (one or two lines, plain words, like the comments around it).
2. **If that is not enough,** also clear clippy's output before the tests compile: in
   `workspaceCommands`, run `cargo clean` (or remove `target/debug`, whichever frees more without
   breaking the test run) between the `cargo clippy` and `cargo test` lines. Comment why.

Don't change the checks' meaning: the same clippy command with `-D warnings`, the same tests,
`--no-fail-fast` kept, the driven suite's commands unchanged apart from the debug setting.

## Prove it

1. Commit the change on `neon/rust-suite-disk` (author yourself as "Neon"; the message says what
   and why in plain words, no model names).
2. With your round 38 setup (build dir on `/tmp/nix-build-tmp`, `cores = 1` or `2`, tmpfs only
   if needed, and say which), run `bash ../neon-prompts/neon-check.sh . rust`. Because the
   derivation changed, this compiles everything: it's the real test. Log `df -h` and `free -m`
   every minute as in round 38. Don't stop early.
3. If `rust` passes, run `driven` and `app` and `python`, then `gates`.
4. Report for each check: pass/fail, time, peak build-dir size, peak RAM, and for `rust` the
   peak build-dir size of step 1 alone if you measured it before adding step 2.
5. If `rust` still doesn't fit after both steps, report the numbers and stop; don't try other
   changes to the repo. Then say what would fit (for example the toolchain without `rust-docs`,
   which would change shipped store paths, so that's mine to decide).

## Return

`git format-patch origin/development` on your branch, and `WrOS-Neon-result-r39.zip` with the
patch, `NEON_REPORT.md` (the change, the four drvPaths before and after, the table, anything
surprising) and the `neon-checks/*.log` files plus the disk log, offered as a download here.
Paste the report in the chat.
