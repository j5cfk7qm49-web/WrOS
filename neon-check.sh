#!/usr/bin/env bash
# Run WrOS's own checks the way GitHub CI does, in a fresh clone.
#
#   bash neon-check.sh <clone-dir> [all|gates|python|rust|driven|app|NAME...]
#
# Each check's full output goes to <clone-dir>/neon-checks/<name>.log; this prints the exit code,
# the time taken and the last lines. The exit code is non-zero if any check failed.
# Uses the flake's pinned toolchain and two public caches (no credentials).
set -uo pipefail

repo=${1:?usage: neon-check.sh <clone-dir> [checks...]}
shift
[ $# -eq 0 ] && set -- all
[ "$1" = all ] && set -- gates python rust driven app

export NIX_CONFIG="experimental-features = nix-command flakes
extra-substituters = https://wros.cachix.org
extra-trusted-public-keys = wros.cachix.org-1:KFVSUPmJI4jpdpXrnoDZdgZ34DwDi7Xum3C25VocojM=
stalled-download-timeout = 30
connect-timeout = 10"

cd "$repo" || exit 2
mkdir -p neon-checks
failed=0
for name in "$@"; do
    case "$name" in
        gates)  cmd=(nix develop -c bash tools/nix-gates.sh) ;;
        python) cmd=(nix build -L --no-link .#checks.x86_64-linux.python-suite) ;;
        rust)   cmd=(nix build -L --no-link .#checks.x86_64-linux.rust-suite) ;;
        driven) cmd=(nix build -L --no-link .#checks.x86_64-linux.rust-driven-suite) ;;
        app)    cmd=(nix build -L --no-link .#checks.x86_64-linux.app-suite) ;;
        *)      cmd=(nix build -L --no-link ".#checks.x86_64-linux.$name") ;;
    esac
    start=$(date +%s)
    printf '== %s: %s\n' "$name" "${cmd[*]}"
    "${cmd[@]}" > "neon-checks/$name.log" 2>&1
    rc=$?
    printf '== %s: exit %s after %ss\n' "$name" "$rc" "$(( $(date +%s) - start ))"
    tail -n 20 "neon-checks/$name.log"
    [ "$rc" -eq 0 ] || failed=1
done
exit "$failed"
