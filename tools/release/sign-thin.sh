#!/usr/bin/env bash
# NixOS-WSL. Sign (#169, from rc24) a NixOS
# update as a THIN delta from the baseline in baseline-toplevel.txt (packages cache.nixos.org
# serves are left out; laptops fetch them from there), check it as the Pages workflow will, and
# archive it as wros-nixos-updates-thin.tar (the name release-updates.yml looks for first).
# usage: sign-thin.sh OUT SRC
#   OUT: what qualify.sh built and passed (unsigned/, baseline-paths.txt, baseline-toplevel.txt,
#        qualified.sha256). A later build, or a changed file, is refused.
#   SRC: the release's source tree (for tools/, the engines and the pinned signer)
# Output: OUT/{signed/,wros-nixos-updates-thin.tar,.sha256,sign.log}. Nothing is published.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_BUILD_TREE WROS_KEYS
out="$1"; src="$2"
(cd "$out" && sha256sum --quiet -c qualified.sha256) >&2 \
  || { echo "$out is not what qualify.sh passed: qualify it again before signing" >&2; exit 1; }
[ ! -r "$out/commit.txt" ] || echo "signing the build of $(cat "$out/commit.txt")"
export NIX_CONFIG="experimental-features = nix-command flakes"
pin=(--inputs-from "$WROS_BUILD_TREE")
py=$(nix build --no-link --print-out-paths "${pin[@]}" "nixpkgs#python3^out")/bin/python3
gnupg=$(nix build --no-link --print-out-paths "${pin[@]}" "nixpkgs#gnupg^out")
test -x "$py" && test -x "$gnupg/bin/gpg" && test -x "$gnupg/bin/gpgv"
work=$(mktemp -d); check=$(mktemp -d)
trap 'rm -rf "$work" "$check"' EXIT
mkdir -p "$work/src"
cp -r "$src/tools" "$src/os" "$src/nixos" "$work/src/"
grep -q "^GPG = 'gpg'$" "$work/src/tools/build-nixos-update-bundle.py"
sed -i "s#^GPG = 'gpg'\$#GPG = '$gnupg/bin/gpg'#" "$work/src/tools/build-nixos-update-bundle.py"
for engine in "$work/src/os/scripts/wros-update-engine.py" "$work/src/nixos/scripts/wros-update-engine.py"; do
  [ -f "$engine" ] && sed -i "s#'/usr/bin/gpgv'#'$gnupg/bin/gpgv'#" "$engine"
done
grep -q "'$gnupg/bin/gpgv'" "$work/src/os/scripts/wros-update-engine.py"
src="$work/src"
keys=$WROS_KEYS
version=$("$py" -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$out/unsigned/closure-manifest.json")
fingerprint=$(grep -v '^#' "$keys/update-signers" | tr -d ' \n')
log=$out/sign.log
tarball=wros-nixos-updates-thin.tar
rm -rf "$out/signed" "${out:?}/$tarball"
grep -q "$fingerprint" "$src/os/config/update-trust/update-signers" \
  || { echo "release key $fingerprint is not the pinned signer in the tree" >&2; exit 1; }
"$py" -I "$src/tools/build-nixos-update-bundle.py" "$out/unsigned" --out "$out/signed" \
  --gnupg-home "$keys/gnupg" --key-id "$fingerprint" --expect-fingerprint "$fingerprint" \
  --use-primary --valid-days 30 --thin \
  --baseline-toplevel "$(cat "$out/baseline-toplevel.txt")" \
  --baseline-store-paths "$out/baseline-paths.txt" > "$log" 2>&1 \
  || { tail -5 "$log" >&2; exit 1; }
tar -C "$out/signed" -cf "$out/$tarball" .
"$py" -I "$src/tools/publish-nixos-updates.py" check-bundle "$out/$tarball" "$check/nixos-updates" "$version" >> "$log" 2>&1 \
  || { tail -5 "$log" >&2; exit 1; }
echo "largest files:" >> "$log"
find "$check/nixos-updates" -type f -printf '%s %P\n' | sort -n -r | sed -n '1,5p' >> "$log"
big=$(find "$check/nixos-updates" -type f -size +99M)
du -sh "$check/nixos-updates" >> "$log"
[ -z "$big" ] || { echo "too large for Pages: $big" >&2; exit 1; }
(cd "$out" && sha256sum "$tarball" > "$tarball.sha256")
tail -12 "$log"; cat "$out/$tarball.sha256"
