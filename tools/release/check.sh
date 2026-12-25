#!/usr/bin/env bash
# NixOS-WSL. Check a worktree offline, uncommitted changes included, with its own flake.lock.
# The copy goes to DST (~/check-<worktree> unless set): a new folder, or an earlier copy.
# usage: SRC=<worktree> [CHECK=python-suite] check.sh py       one flake check
#        SRC=<worktree> check.sh gates                       the repository gates
#        SRC=<worktree> TARGET=<cargo folder> check.sh all   fmt, clippy and the Rust tests
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
    py|gates|all) ;;
    *) echo "usage: SRC=<worktree> check.sh py|gates|all" >&2; exit 2 ;;
esac
export NIX_CONFIG="experimental-features = nix-command flakes"
export CARGO_NET_OFFLINE=true
src=${SRC:?SRC=the worktree to check}
dst=${DST:-$HOME/check-$(basename "$src")}
[[ $dst == /* ]] || dst=$PWD/$dst  # a link stays one: folder_ok looks beside it
# Two worktrees of the same name share a copy, and DST can name the folder releases are built in.
. "$here/settings.sh"; one_at_a_time
. "$here/sync-src.sh"; folder_ok "$dst" && outside_source "$dst" || exit 1
mkdir -p "$dst"; note_folder "$dst"
# As in sync_src: a file is copied if what it says changed, and then has a new time for Cargo.
rsync -a --checksum --no-times --delete --exclude /.git --exclude /target --exclude /build --exclude /result \
    --exclude __pycache__ "$src/" "$dst/"
target=${TARGET:-}; [[ -z $target || $target == /* ]] || target=$PWD/$target
cd "$dst"
case "$1" in
    py)
        nix build --offline --no-update-lock-file --no-link -L "path:.#checks.x86_64-linux.${CHECK:-python-suite}"
        ;;
    gates)
        # As in qualify.sh: some gates ask git which files it tracks, and the copy has no .git.
        rm -rf "$dst/.git"
        nix develop --offline --no-update-lock-file path:. -c \
            bash -c 'git init -q && git add -A && bash tools/nix-gates.sh'
        ;;
    all)
        export CARGO_TARGET_DIR=${target:?TARGET=the folder cargo builds in}
        export GRIMOIRE_BINARY=$CARGO_TARGET_DIR/debug/grimoire
        # Flushes to disk do nothing during the tests, as in nixos/pkgs/rust-packages.nix.
        eatmydata=$(nix build --offline --no-link --print-out-paths --inputs-from path:. nixpkgs#libeatmydata)
        nix develop --offline --no-update-lock-file path:. -c env TMPDIR=/tmp bash -c '
            set -eu
            printf "== fmt\n"
            cargo fmt --all -- --check
            export LD_PRELOAD=$1/lib/libeatmydata.so
            printf "== clippy\n"
            cargo clippy --locked -j4 --workspace --all-targets -- -D warnings
            printf "== tests\n"
            cargo test --locked --no-fail-fast -j4 --workspace
        ' bash "$eatmydata"
        ;;
esac
exit; }
