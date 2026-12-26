#!/usr/bin/env bash
# NixOS-WSL. Build flake outputs one at a time from a copy of WROS_SRC and record
# pass/fail with the tail of each log. usage: build.sh <name> <attr>...   (logs in ~/build-<name>/)
# Every one is tried; the exit status says whether all of them passed.
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_SRC WROS_BUILD_TREE WROS_LOCK WROS_GIT
one_at_a_time
[ $# -ge 2 ] || { echo "usage: build.sh <name> <attr>..." >&2; exit 2; }
name="$1"; shift
# shellcheck disable=SC2034  # read by sync_src
src=$WROS_SRC
work=$WROS_BUILD_TREE
# Cleared before anything can fail, so an earlier run's results are never read as this one's.
logs="$HOME/build-$name"; mkdir -p "$logs" && : > "$logs/summary.txt" || exit 1
. "$here/sync-src.sh"; sync_src || exit 1
cd "$work" || exit 1
cp "$WROS_LOCK" flake.lock || exit 1
# WSL keeps resetting /dev/kvm to root:109 0660 (seen after `wsl --shutdown` and again when
# later wsl.exe sessions attach). The Nix build users then cannot open it and every test VM
# silently falls back to software emulation. Reapply NixOS's own udev rule now, and keep
# reapplying it while this build runs, since each VM opens /dev/kvm when it starts.
kvm_ok() { [ "$(stat -c %a /dev/kvm 2>/dev/null)" = 666 ]; }
kvm_ok || { sudo udevadm trigger --action=add --name-match=kvm; sudo udevadm settle; }
echo "kvm: $(stat -c '%A %G' /dev/kvm)"
# Without the release lock (8), which its last `sleep` would hold after this script ends.
( while sleep 2; do kvm_ok || sudo chmod 0666 /dev/kvm; done ) 8>&- &
kvm_guard=$!
trap 'kill $kvm_guard 2>/dev/null' EXIT
export NIX_CONFIG="experimental-features = nix-command flakes"
bad=0
for attr in "$@"; do
  safe=$(echo "$attr" | tr -c 'A-Za-z0-9._-' '_')
  start=$(date +%s)
  nix build --no-update-lock-file "path:.#$attr" --no-link --print-out-paths -L --cores 6 -j 2 ${NIX_EXTRA:-} > "$logs/$safe.log" 2>&1
  rc=$?; [ "$rc" = 0 ] || bad=1
  echo "$attr rc=$rc $(( $(date +%s) - start ))s $(tail -1 "$logs/$safe.log" | cut -c1-120)" | tee -a "$logs/summary.txt"
done
echo DONE >> "$logs/summary.txt"
exit "$bad"
exit; }
