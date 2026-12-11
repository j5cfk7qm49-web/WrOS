# WrOS, Neon round 76: what can your sandbox run?

No product code this round. A probe: find out which of the coordinator's checks your sandbox can
run, so more work can come to you with its checks done. Record every step, even failures: a clear
"no, because X" is as useful as a yes.

Work in a fresh clone of `origin/development` (public repo, no credentials needed). Don't push
anywhere, don't use or ask for any token or account, and don't change tracked files. Install
things only inside your sandbox.

For each step write down: the exact command, whether it worked, how long it took, and the last
lines of output when it failed. Stop a step after about 20 minutes and move on.

## 0. The sandbox

OS and version, CPU count, RAM, free disk, whether you are root, whether `apt`/`pip` work,
whether `/dev/kvm` exists, the longest a single command may run, and whether you can reach
`https://cache.nixos.org`, `https://wros.cachix.org` and `https://github.com`.

## 1. Install Nix

Try in order and stop at the first that works:
1. `sh <(curl -L https://nixos.org/nix/install) --no-daemon` (needs a writable `/nix`; if you
   are root, `mkdir -m 0755 /nix` first).
2. `nix-portable` (https://github.com/DavHau/nix-portable), which needs no `/nix`.
3. A static Nix binary with a store under your home directory (`--store ~/nix-store`).

Then enable flakes (`experimental-features = nix-command flakes`) and add the project's public
read-only cache: `nix run nixpkgs#cachix -- use wros` (no token; it only adds a substituter and
its public key). Report `nix --version`.

## 2. The pinned toolchain

In the clone: `nix develop --no-write-lock-file -c bash -c 'rustc --version; cargo --version; python3 --version'`.
Compare with the Rust you used in rounds 74 and 75.

## 3. The coordinator's checks (the same ones the coordinator runs before every PR)

Inside `nix develop --no-write-lock-file -c ...`, each as its own step:
1. `cargo fmt --all -- --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo test --locked --no-fail-fast --workspace` (say how many pass and fail, and name every
   failure). In rounds 74 and 75 the 17 `lexicon_ui_tests` / `prose_ui_tests` failures were
   WordNet and the pinned Python missing: do they pass here?
4. `bash tools/nix-gates.sh`
5. `nix build --no-write-lock-file --no-link -L .#checks.x86_64-linux.python-suite`

## 4. A VM test

Only if `/dev/kvm` exists: `nix build --no-write-lock-file --no-link -L .#checks.x86_64-linux.wayland-lock`.
If there is no KVM, skip it and say so; don't try without it.

## 5. Headless sway

The desk work drives sway over IPC. Try sway 1.12 headless with the repo's pinned nixpkgs:

```sh
P=github:NixOS/nixpkgs/dd3cfcafd3168dacca0c76edcb40f60247041ade
export XDG_RUNTIME_DIR=$(mktemp -d) WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
printf 'output HEADLESS-1 resolution 1280x800\ndefault_border none\nxwayland disable\n' > "$XDG_RUNTIME_DIR/config"
nix shell $P#sway $P#foot $P#jq -c bash -c '
  sway -c "$XDG_RUNTIME_DIR/config" > "$XDG_RUNTIME_DIR/sway.log" 2>&1 &
  for i in $(seq 50); do ls "$XDG_RUNTIME_DIR"/sway-ipc.* >/dev/null 2>&1 && break; sleep 0.2; done
  export SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.* | head -1) WAYLAND_DISPLAY=wayland-1
  foot --app-id probe-a sleep 60 & foot --app-id probe-b sleep 60 & sleep 3
  swaymsg -t get_tree | jq -c "[.. | objects | select(.app_id != null) | {app_id, layout, w: .rect.width}]"
  swaymsg exit'
```

Success is two windows of width 640 in the printed list.

## 6. Anything else

Any other limit you hit (time, disk, memory, network, prompts that stopped you), and what you
would need to run the rest.

## Deliver

`WrOS-Neon-result-r76.zip` with `NEON_REPORT.md` (one table: step, command, worked?, time, note;
then the details) and `logs/` (one log per step). No patches this round.
