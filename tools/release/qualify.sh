#!/usr/bin/env bash
# NixOS-WSL. Qualify and build any WrOS release (rc31 on). From `git archive` of REV in SRC:
#   1. flake.lock and os/VERSION, then the repository gates: a failure stops here;
#   2. warm the store (fetch what cache.nixos.org has), timed apart so check times compare;
#   3. every check in flake.nix one at a time, read from the flake, so a new check needs no edit
#      here (ONLY="a b" runs just those, as after a fix; SKIP="a b" leaves some out);
#   4. if all passed: the release system and unsigned bundle with the delta from LAPTOP's
#      rooted toplevel (the version laptops run) and ALSO's paths counted as present, and with
#      WITH_ISO=1 the ISO and its Rufus-stick and CD boot checks;
#   5. qualified.sha256 beside the release: the files that passed, which sign-thin.sh asks for.
# Every step's seconds go to ~/build-$NAME/steps.txt; the checks' to ~/build-$NAME/summary.txt.
# usage: RC=31 LAPTOP=30 ALSO=29 WITH_ISO=1 bash qualify.sh
#   (SRC defaults to WROS_WORK/rcRC, REV to HEAD, NAME to rcRCq, EXTRA to packages.x86_64-linux.hp-measure)
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_WORK WROS_BUILD_TREE WROS_LOCK WROS_GIT WROS_BASELINES WROS_CLIENTS
one_at_a_time
: "${RC:?RC=31}" "${LAPTOP:?LAPTOP=30 (the release laptops run)}"
export WROS_SRC=${SRC:-$WROS_WORK/rc$RC}
name=${NAME:-rc${RC}q}
extra=${EXTRA-packages.x86_64-linux.hp-measure}
logs="$HOME/build-$name"; mkdir -p "$logs"
steps="$logs/steps.txt"; : > "$steps"
export NIX_CONFIG="experimental-features = nix-command flakes"
t0=$(date +%s); last=$t0
step() { local now; now=$(date +%s); echo "$1 $(( now - last ))s" | tee -a "$steps"; last=$now; }
fail() { echo "$*" >&2; step "stopped"; exit 1; }
. "$here/sync-src.sh"
# What passed before stops counting now, however early this run fails: sign-thin.sh needs the record.
out=$WROS_WORK/rc$RC-release/build
{ folder_ok "$out" results && apart "$out" "$WROS_BUILD_TREE"; } || fail "the release would go there"
rm -f "$out/qualified.sha256" || fail "could not take back what passed before"

# Every step copies the source again, so settle the commit once: HEAD may move while the checks run.
WROS_REV=$(repo_git "$WROS_SRC" rev-parse --verify "${REV:-HEAD}^{commit}") || fail "no commit ${REV:-HEAD} in $WROS_SRC"
export WROS_REV
# The baselines are only read after the long build. `readlink` gives a path for one that is gone, too.
complete() { nix-store -qR "$1" > /dev/null 2>&1; }
base=$(readlink -f "$WROS_BASELINES/rc$LAPTOP")
complete "$base" || fail "the store has no complete system for rc$LAPTOP"
# ALSO: releases (29) or store paths every laptop taking this update holds besides rc$LAPTOP.
also=""
for v in ${ALSO:-}; do
  case $v in /nix/store/*) top=$v ;; *) top=$(readlink -f "$WROS_BASELINES/rc$v") ;; esac
  complete "$top" || fail "the store has no complete system for $v"
  also+=" $top"
done

# 1. The gates, on the committed tree (copied the way the checks will see it).
work=$WROS_BUILD_TREE
# shellcheck disable=SC2034  # read by sync_src
src=$WROS_SRC
sync_src || fail "could not copy the source"
cmp -s "$work/flake.lock" "$WROS_LOCK" || fail "flake.lock is not the pinned lock"
# Every later step reads the lock again, and the pinned one may change while the checks run.
cp "$work/flake.lock" "$logs/flake.lock" || fail "could not keep the lock"
export WROS_LOCK=$logs/flake.lock
grep -Fqx "0.1.0~rc$RC" "$work/os/VERSION" || fail "os/VERSION is not 0.1.0~rc$RC"
gates=$(cd "$work" && nix develop --no-update-lock-file path:. -c bash -c 'git init -q && git add -A && bash tools/nix-gates.sh' 2>&1)
gates_rc=$?; rm -rf "$work/.git"
echo "$gates" | tail -4
step "gates rc=$gates_rc"
[ "$gates_rc" = 0 ] || fail "gates failed; nothing else run"

# 2. Warm the store: what the heaviest outputs would fetch (the VM tests' systems share it).
c=checks.x86_64-linux
if [ -z "${ONLY:-}" ]; then
  for attr in $c.rust-suite $c.rust-driven-suite $c.app-suite \
      nixosConfigurations.wros.config.system.build.toplevel packages.x86_64-linux.wros-iso; do
    (cd "$work" && nix build --no-update-lock-file --dry-run "path:.#$attr" 2>&1) | awk '/will be fetched/{f=1;next} /will be built/{f=0} f&&/^ *\/nix\/store/{print $1}'
  done | sort -u > "$logs/fetch.txt"
  [ -s "$logs/fetch.txt" ] && xargs -a "$logs/fetch.txt" nix-store -r --quiet > /dev/null 2>&1
  step "warm ($(wc -l < "$logs/fetch.txt") paths fetched)"
fi

# 3. The checks.
if [ -n "${ONLY:-}" ]; then
  attrs=""; for a in $ONLY; do attrs+=" $c.$a"; done
else
  names=$(cd "$work" && nix eval --no-update-lock-file --json "path:.#$c" --apply builtins.attrNames | tr -d '[]"' | tr ',' ' ') \
    || fail "could not list the checks in flake.nix"
  attrs=""
  for a in $names; do [[ " ${SKIP:-} " == *" $a "* ]] || attrs+=" $c.$a"; done
  attrs+=" $extra"
fi
# shellcheck disable=SC2086
bash "$here/build.sh" "$name" $attrs 2>&1 | tail -40
checks_rc=${PIPESTATUS[0]}
step "checks"
grep -qx DONE "$logs/summary.txt" 2>/dev/null || fail "the checks did not finish (no summary); not building the release"
grep -v '^DONE' "$logs/summary.txt" | grep -qv ' rc=0 ' && fail "a check failed; not building the release"
[ "$checks_rc" = 0 ] || fail "build.sh failed; not building the release"

# 4. The release.
echo "baseline rc$LAPTOP: $base${also:+; also present:$also}"
ALSO_PRESENT="$also" WITH_ISO=${WITH_ISO:-0} bash "$here/release-build.sh" "$out" "$base" \
  2>&1 | tee "$logs/release.txt" | grep -v '^[0-9]*s '
release_rc=${PIPESTATUS[0]}
grep '^[0-9]*s ' "$logs/release.txt" | while read -r s what; do echo "release $what $s"; done >> "$steps"
{ [ "$release_rc" = 0 ] && grep -q '^DONE' "$logs/release.txt"; } || fail "the release build failed"
step "release"
if [ "${WITH_ISO:-0}" = 1 ]; then
  # The ISO in the store (release-build.sh prints where).
  isodir=$(sed -n 's/^iso store: //p' "$logs/release.txt")
  bash "$here/iso-checks.sh" "$isodir" "$WROS_WORK/rc$RC-release/iso-check" 2>&1 | tail -20
  iso_rc=${PIPESTATUS[0]}
  step "iso boot checks rc=$iso_rc"
  [ "$iso_rc" = 0 ] || fail "an ISO boot check failed"
fi
# Last, so a build that failed anything has none (release-build.sh empties the folder first).
# qualified.txt tells whoever signs it which commit this is and which checks ran.
checks="every one"
[ -z "${SKIP:-}" ] || checks="all but $SKIP"
[ -z "${ONLY:-}" ] || checks="only $ONLY"
(cd "$out" && printf 'commit %s\nchecks: %s\n' "$WROS_REV" "$checks" > qualified.txt &&
  passed=$(find . -type f -print0 | sort -z | xargs -0 sha256sum) &&
  echo "$passed" > qualified.new && mv qualified.new qualified.sha256) || fail "could not note which files passed"
echo "total $(( $(date +%s) - t0 ))s" | tee -a "$steps"
exit; }
