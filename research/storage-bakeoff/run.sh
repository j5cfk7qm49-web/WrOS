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
# The worktree's .git points at a Windows path Nix can't follow, so use a plain copy (as check.sh does).
FLAKE_WIN=/mnt/c/Users/lettuce/Documents/ChatGPT/WrOS/storage-bakeoff
FLAKE="$HOME/bakeoff-flake"
BIN="$CARGO_TARGET_DIR/release/storage-bakeoff"
mkdir -p "$OUT"

LB="$HOME/ladybug-src"
LB_BUILD="$LB/build/release"
# Set after `ladybug`: where our own LadybugDB build put its library and the fts add-on.
[ -f "$OUT/ladybug.env" ] && . "$OUT/ladybug.env"

step() { # axis engine phase dir
  taskset -c 0,1 "$BIN" "$1" "$2" "$3" "$4" >> "$OUT/results.jsonl" 2>> "$OUT/stderr.log" \
    || echo "{\"axis\":\"$1\",\"engine\":\"$2\",\"phase\":\"$3\",\"crashed\":true}" >> "$OUT/results.jsonl"
}

case "$1" in
  ladybug)
    # LadybugDB 0.23.1 from its own repository, with the full-text add-on built locally.
    [ -d "$LB/.git" ] || nix --extra-experimental-features "nix-command flakes" shell nixpkgs#git -c git clone -q --depth 1 --branch v0.23.1 https://github.com/LadybugDB/ladybug "$LB"
    cd "$LB" || exit 2
    # Add-ons live in a submodule; fetch only that one, at the commit 0.23.1 pins.
    [ -f extension/CMakeLists.txt ] || nix --extra-experimental-features "nix-command flakes" shell nixpkgs#git -c git submodule update --init --depth 1 extension
    cat .git/HEAD
    # LadybugDB's CMake requires OpenSSL 3; `nix shell` sets no search paths, so name it directly.
    ssl=$(nix build --no-link --print-out-paths nixpkgs#openssl.out | head -n 1)
    ssldev=$(nix build --no-link --print-out-paths nixpkgs#openssl.dev | head -n 1)
    nix shell nixpkgs#cmake nixpkgs#ninja nixpkgs#gcc nixpkgs#python3 -c bash -c "
      cmake -S . -B '$LB_BUILD' -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_SHELL=OFF \
        -DBUILD_SINGLE_FILE_HEADER=ON -DAUTO_UPDATE_GRAMMAR=OFF -DBUILD_EXTENSIONS=fts \
        -DOPENSSL_INCLUDE_DIR='$ssldev/include' -DOPENSSL_CRYPTO_LIBRARY='$ssl/lib/libcrypto.so' \
        -DOPENSSL_SSL_LIBRARY='$ssl/lib/libssl.so' \
        -DCMAKE_CXX_FLAGS='-include cstdint' >'$OUT/ladybug-cmake.log' 2>&1 &&
      cmake --build '$LB_BUILD' -j4 > '$OUT/ladybug-build.log' 2>&1" || {
        for f in "$OUT/ladybug-cmake.log" "$OUT/ladybug-build.log"; do echo "== $f"; tail -n 30 "$f"; done; exit 1; }
    lib=$(find "$LB_BUILD" -name 'liblbug.so' | head -1)
    hdr=$(find "$LB_BUILD" "$LB/src/include" -name 'lbug.hpp' | head -1)
    ext=$(find "$LB" -name 'libfts.lbug_extension' | head -1)
    echo "lib=$lib hdr=$hdr ext=$ext"
    [ -n "$lib" ] && [ -n "$hdr" ] && [ -n "$ext" ] || exit 1
    # The Rust crate expects the release package's layout: lbug.hpp and the C API's lbug.h together.
    inc="$OUT/lbug-include"; mkdir -p "$inc"
    cp "$hdr" "$inc/lbug.hpp" && cp "$LB/src/include/c_api/lbug.h" "$inc/lbug.h" || exit 1
    printf 'export LBUG_SHARED=1 LBUG_LIBRARY_DIR=%s LBUG_INCLUDE_DIR=%s LBUG_FTS_EXT=%s LD_LIBRARY_PATH=%s\n' \
      "$(dirname "$lib")" "$inc" "$ext" "$(dirname "$lib")" > "$OUT/ladybug.env"
    du -sh "$lib" "$ext"
    ;;
  build)
    rsync -a --delete --exclude target "$SRC_WIN/" "$SRC/"
    rsync -a --delete --exclude /.git --exclude /target --exclude /build --exclude /result \
      --exclude __pycache__ "$FLAKE_WIN/" "$FLAKE/"
    cd "$SRC" || exit 2
    FEATURES="${FEATURES:-text,graph-sqlite,graph-grafeo,graph-lbug}"
    # LadybugDB links against our own build from `ladybug`; never fetch a prebuilt archive.
    [ -n "${LBUG_LIBRARY_DIR:-}" ] || { echo "run ./run.sh ladybug first"; exit 1; }
    # A failed build must stop the run, never leave an older binary to be measured.
    rm -f "$BIN"
    nix develop --offline "$FLAKE" -c \
      cargo build --release -j4 --features "$FEATURES" > "$OUT/build.log" 2>&1
    status=$?
    grep -vE "^\s+(Compiling|Downloaded|Downloading)" "$OUT/build.log" | tail -40
    [ "$status" -eq 0 ] && [ -x "$BIN" ] || { echo "build failed"; exit 1; }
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
  history)
    # Loro only: named versions and a late-syncing device against a trimmed file.
    d="$OUT/text-loro-history"; rm -rf "$d"; mkdir -p "$d"
    step text loro history "$d"
    ;;
  history-sync)
    # Loro only: trimming across devices and real snapshot sizes, for a normal and a
    # revision-heavy writer (12 deletions a day instead of 5).
    for dels in 5 12; do
      d="$OUT/text-loro-sync-$dels"; rm -rf "$d"; mkdir -p "$d"
      export BAKEOFF_DELS=$dels; step text loro history-sync "$d"
      for f in snap-600.bin text-600.txt full-600.bin; do
        printf '%s dels=%s %s raw=%s gzip9=%s zstd19=%s\n' "sizes" "$dels" "$f" \
          "$(stat -c %s "$d/$f")" "$(gzip -9 -c "$d/$f" | wc -c)" \
          "$(nix shell nixpkgs#zstd -c zstd -19 -q -c "$d/$f" | wc -c)" | tee -a "$OUT/snapshot-sizes.txt"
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
