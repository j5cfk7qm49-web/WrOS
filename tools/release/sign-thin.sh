#!/usr/bin/env bash
# NixOS-WSL. Sign (#169, from rc24) a NixOS
# update as a THIN delta from the baseline in baseline-toplevel.txt (packages cache.nixos.org
# serves are left out; laptops fetch them from there), check it as the Pages workflow will, and
# archive it as wros-nixos-updates-thin.tar (the name release-updates.yml looks for first).
# usage: sign-thin.sh OUT SRC COMMIT
#   OUT: what qualify.sh built and passed (unsigned/, baseline-paths.txt, baseline-toplevel.txt,
#        qualified.sha256). A later build, or a changed or added file, is refused.
#   SRC: the release's worktree
#   COMMIT: the commit you mean to sign. OUT must be its build. Its own tools/, engines, pinned
#        signer, Python and GnuPG are used, whatever SRC has checked out or was built last.
# Output: OUT/{signed/,wros-nixos-updates-thin.tar,.sha256,sign.log}, replaced only once the new one
# has passed every check. Nothing is published. It needs the network: a thin update asks
# cache.nixos.org which packages it has. build-nixos-update-bundle.py without --thin doesn't.
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_KEYS WROS_GIT
one_at_a_time
[ $# = 3 ] || { echo "usage: sign-thin.sh OUT SRC COMMIT" >&2; exit 2; }
out="$1"; src="$2"
commit=$(repo_git "$src" rev-parse --verify "$3^{commit}") || { echo "no commit $3 in $src" >&2; exit 1; }
work=$(mktemp -d)
# The new files change places with the last ones through two folders beside them, by renaming. While
# both folders exist the change isn't finished, and this puts the last ones back.
tarball=wros-nixos-updates-thin.tar
results=(signed "$tarball" "$tarball.sha256" sign.log)
new=$out/.new-signed; old=$out/.old-signed
settle() {
  [ -d "$old" ] || return 0
  if [ -d "$new" ]; then
    local f
    for f in "${results[@]}"; do
      [ -e "$new/$f" ] || [ ! -e "$out/$f" ] || mv "$out/$f" "$new/$f" || return 1
      [ ! -e "$old/$f" ] || mv "$old/$f" "$out/$f" || return 1
    done
    echo "the last signed files are back in $out; the new ones are in $new" >&2
  fi
  rm -rf "$old"
}
trap 'settle; rm -rf "$work"' EXIT
trap 'exit 130' HUP INT TERM
settle
mkdir -p "$work/in" "$work/src"
# Check and sign a copy of our own, so nothing can change in between. What is signed must be on the
# list, not only unchanged where it is listed.
passed() {
  local inputs=(qualified.txt baseline-paths.txt baseline-toplevel.txt unsigned)
  cp "$out/qualified.sha256" "$work/list" || return 1
  (cd "$out" && sha256sum --quiet -c "$work/list" && cp -rL "${inputs[@]}" "$work/in/") || return 1
  (cd "$work/in" && find . -type f -print0 | xargs -0 sha256sum) | sed 's/ [*]/  /' | LC_ALL=C sort > "$work/copy"
  sed 's/ [*]/  /' "$work/list" | grep -E '  \./(qualified\.txt|baseline-[a-z]*\.txt|unsigned/.*)$' |
    LC_ALL=C sort | diff - "$work/copy"
}
passed >&2 || { echo "$out is not what qualify.sh passed: qualify it again before signing" >&2; exit 1; }
in=$work/in
built=$(sed -n 's/^commit //p' "$in/qualified.txt")
[ "$built" = "$commit" ] || { echo "$out is commit $built, not $commit" >&2; exit 1; }
echo "signing:"; cat "$in/qualified.txt"
export NIX_CONFIG="experimental-features = nix-command flakes"
repo_git "$src" archive --format=tar "$commit" tools os nixos flake.nix flake.lock | tar -x -C "$work/src"
pin=(--inputs-from "path:$work/src")
py=$(nix build --no-link --print-out-paths "${pin[@]}" "nixpkgs#python3^out")/bin/python3
gnupg=$(nix build --no-link --print-out-paths "${pin[@]}" "nixpkgs#gnupg^out")
test -x "$py" && test -x "$gnupg/bin/gpg" && test -x "$gnupg/bin/gpgv"
grep -q "^GPG = 'gpg'$" "$work/src/tools/build-nixos-update-bundle.py"
sed -i "s#^GPG = 'gpg'\$#GPG = '$gnupg/bin/gpg'#" "$work/src/tools/build-nixos-update-bundle.py"
# Where the signature check is; in older commits, it is in the second file.
checks=("$work/src/nixos/scripts/wros_update_common.py" "$work/src/os/scripts/wros-update-engine.py")
for file in "${checks[@]}"; do
  [ ! -f "$file" ] || sed -i "s#'/usr/bin/gpgv'#'$gnupg/bin/gpgv'#" "$file"
done
grep -qs "'$gnupg/bin/gpgv'" "${checks[@]}"
src="$work/src"
keys=$WROS_KEYS
version=$("$py" -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$in/unsigned/closure-manifest.json")
# As laptops read theirs: a comment can follow a fingerprint, and small letters count as capitals.
signers() { sed 's/#.*//' "$1" | tr -d ' \t\r' | tr a-f A-F; }
fingerprint=$(signers "$keys/update-signers" | tr -d '\n')
log=$work/sign.log
{ [ -n "$fingerprint" ] && signers "$src/os/config/update-trust/update-signers" | grep -xF -- "$fingerprint" > /dev/null; } \
  || { echo "release key $fingerprint is not the pinned signer in the tree" >&2; exit 1; }
"$py" -I "$src/tools/build-nixos-update-bundle.py" "$in/unsigned" --out "$work/signed" \
  --gnupg-home "$keys/gnupg" --key-id "$fingerprint" --expect-fingerprint "$fingerprint" \
  --use-primary --valid-days 30 --thin \
  --baseline-toplevel "$(cat "$in/baseline-toplevel.txt")" \
  --baseline-store-paths "$in/baseline-paths.txt" > "$log" 2>&1 \
  || { tail -20 "$log" >&2; exit 1; }
(cd "$work" && tar -C signed -cf "$tarball" . && sha256sum "$tarball" > "$tarball.sha256")
check=$work/check; mkdir "$check"
"$py" -I "$src/tools/publish-nixos-updates.py" check-bundle "$work/$tarball" "$check/nixos-updates" "$version" >> "$log" 2>&1 \
  || { tail -20 "$log" >&2; exit 1; }
echo "largest files:" >> "$log"
find "$check/nixos-updates" -type f -printf '%s %P\n' | sort -n -r | sed -n '1,5p' >> "$log"
# RELEASE_CHECKLIST.md: every hosted file is smaller than 95,000,000 bytes.
big=$(find "$check/nixos-updates" -type f -size +94999999c)
du -sh "$check/nixos-updates" >> "$log"
[ -z "$big" ] || { echo "too large for Pages: $big" >&2; exit 1; }
rm -rf "$new"; mkdir "$new"
for f in "${results[@]}"; do cp -r "$work/$f" "$new/"; done
mkdir "$old"
for f in "${results[@]}"; do [ ! -e "$out/$f" ] || mv "$out/$f" "$old/$f"; done
for f in "${results[@]}"; do mv "$new/$f" "$out/$f"; done
rmdir "$new"  # from here on, the new ones stay
tail -12 "$log"; cat "$out/$tarball.sha256"
exit; }
