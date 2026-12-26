#!/usr/bin/env bash
# NixOS-WSL. Build a release's installed system and its unsigned update bundle WITH WrOS's Google
# clients (WROS_GOOGLE_CLIENTS, --impure), check the clients are in the system, and copy the
# unsigned bundle plus the baseline's store paths out for signing in Ubuntu.
# usage: release-build.sh OUTDIR BASELINE_TOPLEVEL
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_SRC WROS_BUILD_TREE WROS_LOCK WROS_GIT WROS_CLIENTS WROS_BASELINES
one_at_a_time
# From the caller's folder: this script moves to the build folder, which the next build empties.
out=$1; baseline=$(realpath -m -- "$2")
[[ $out == /* ]] || out=$PWD/$out
# shellcheck disable=SC2034  # read by sync_src
src=$WROS_SRC
work=$WROS_BUILD_TREE
. "$here/sync-src.sh"
folder_ok "$out" results && apart "$out" "$work" || exit 1  # before the long build, not after it
[ -n "${WROS_REV:-}" ] || outside_source "$out" || exit 1  # a commit doesn't have it, a worktree would
rm -f "$out/qualified.sha256"  # what passed before no longer counts
# A copy of its own: the system, the bundle and the ISO each read the file, and a change in between
# would give them different clients.
clients=$(mktemp)
trap 'rm -f "$clients"' EXIT
trap 'exit 130' HUP INT TERM
cat "$WROS_CLIENTS" > "$clients"
# ALSO_PRESENT: more toplevels every laptop taking this bundle still holds (the engine keeps the
# previous generation too). Their paths are left out like the baseline's: the engine skips a
# missing archive whose store path is already present (allow_skipped_present). rc30: rc29 laptops
# came from rc28, and rc28's prose runtime is rc30's again (53 MB not resent).
# Read now: the baseline may be `next`, which soon leads to the new system.
present=$(nix-store -qR "$baseline" ${ALSO_PRESENT:-} | sort -u)
sync_src || exit 1
cd "$work"
cp "$WROS_LOCK" flake.lock
export NIX_CONFIG="experimental-features = nix-command flakes"
export WROS_GOOGLE_CLIENTS="$clients"
logs="$HOME/build-release"; mkdir -p "$logs"
# Lines "Ns what" time each step (qualify.sh collects them).
last=$(date +%s)
lap() { local now; now=$(date +%s); echo "$(( now - last ))s $1"; last=$now; }
# The link keeps this system from garbage collection until the next build. By then the release has its
# own (README.md, "Finish").
top=$(nix build --no-update-lock-file --impure path:.#nixosConfigurations.wros.config.system.build.toplevel --out-link "$WROS_BASELINES/next" --print-out-paths -L --cores 6 -j 2 2> "$logs/toplevel.log")
echo "toplevel: $top"
lap toplevel
# The release must carry the clients, readable, with both entries (contents never printed).
cl="$top/etc/wros/google-client.json"
test -r "$cl" || { echo "release system lacks /etc/wros/google-client.json" >&2; exit 1; }
nix-shell -p jq --run "jq -e '[.linking, .mailbox | .client_id, .client_secret] | all(type == \"string\" and . != \"\")' '$cl' >/dev/null" \
  || { echo "client file incomplete" >&2; exit 1; }
echo "google clients: present in $top"
grep -q '^0.1.0~rc' "$top/etc/wros/version" && echo "version: $(cat "$top/etc/wros/version")"
bundle=$(nix build --no-update-lock-file --impure path:.#wros-update-bundle --no-link --print-out-paths -L --cores 6 -j 2 2> "$logs/bundle.log")
echo "bundle: $bundle"
lap bundle
btop=$(nix-shell -p jq --run "jq -r .toplevel '$bundle/closure-manifest.json'")
[ "$btop" = "$top" ] || { echo "bundle toplevel $btop is not the release system $top" >&2; exit 1; }
empty_folder "$out" results || exit 1
if [ "${WITH_ISO:-0}" = 1 ]; then
  # The ISO installs this same system, clients included.
  isodir=$(nix build --no-update-lock-file --impure path:.#wros-iso --no-link --print-out-paths -L --cores 6 -j 2 2> "$logs/iso.log")
  iso=$(ls "$isodir"/iso/*.iso)
  echo "iso store: $isodir"
  installed=$(nix eval --no-update-lock-file --impure --raw path:.#nixosConfigurations.wros-live.config.environment.etc.\"wros/installed-system-path\".text | tr -d '\n')
  [ "$installed" = "$top" ] || { echo "ISO installs $installed, not the release system $top" >&2; exit 1; }
  cp "$iso" "$out/"
  (cd "$out" && sha256sum "$(basename "$iso")" > "$(basename "$iso").sha256")
  echo "iso: $(basename "$iso") $(cut -d' ' -f1 "$out/$(basename "$iso").sha256")"
  lap iso
fi
cp -r "$bundle" "$out/unsigned"; chmod -R u+w "$out/unsigned"
echo "$present" > "$out/baseline-paths.txt"
echo "$baseline" > "$out/baseline-toplevel.txt"
echo "$top" > "$out/toplevel.txt"
du -sh "$out/unsigned"
echo DONE
exit; }
