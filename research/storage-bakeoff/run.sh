#!/usr/bin/env bash
# run.sh build|text|graph [engines...]
# Builds the throwaway storage comparison and runs it, one process per step, on two CPU cores.
# Results are JSON lines in $OUT/results.jsonl. Disk numbers are WSL's, not the HP Stream's eMMC.
set -u
SRC_WIN=/mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/storage-bakeoff/research/storage-bakeoff
SRC="$HOME/bakeoff-src"
OUT="${OUT:-$HOME/bakeoff-out}"
export CARGO_TARGET_DIR="$HOME/rc36-target-bakeoff"
export NIX_CONFIG="experimental-features = nix-command flakes"
FLAKE=/mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/storage-bakeoff
BIN="$CARGO_TARGET_DIR/release/storage-bakeoff"
mkdir -p "$OUT"

step() { # axis engine phase dir
  taskset -c 0,1 "$BIN" "$1" "$2" "$3" "$4" >> "$OUT/results.jsonl" 2>> "$OUT/stderr.log" \
    || echo "{\"axis\":\"$1\",\"engine\":\"$2\",\"phase\":\"$3\",\"crashed\":true}" >> "$OUT/results.jsonl"
}

case "$1" in
  build)
    rsync -a --delete --exclude target "$SRC_WIN/" "$SRC/"
    cd "$SRC" || exit 2
    FEATURES="${FEATURES:-text,graph-sqlite,graph-grafeo,graph-lbug}"
    # LadybugDB: build its C++ core from the bundled source, never fetch a prebuilt archive.
    export LBUG_BUILD_FROM_SOURCE=1
    nix develop --offline "$FLAKE" -c nix shell nixpkgs#cmake nixpkgs#ninja -c \
      cargo build --release -j2 --features "$FEATURES" 2>&1 | grep -vE "^\s+(Compiling|Downloaded|Downloading)" | tail -40
    ls -la "$BIN"
    ;;
  text)
    shift
    for e in "${@:-loro yrs-gc yrs-keep automerge sqlite}"; do
      for e1 in $e; do
        d="$OUT/text-$e1"; rm -rf "$d"; mkdir -p "$d"
        for p in build open open-trim merge merge-trim edit; do step text "$e1" "$p" "$d"; done
      done
    done
    ;;
  graph)
    shift
    for e in "${@:-sqlite ladybug grafeo}"; do
      for e1 in $e; do
        d="$OUT/graph-$e1"; rm -rf "$d"; mkdir -p "$d"
        for p in build query; do step graph "$e1" "$p" "$d"; done
      done
    done
    ;;
esac
