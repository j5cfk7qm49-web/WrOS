#!/usr/bin/env bash
# NixOS-WSL. Make a USB-stick image the way Rufus's "ISO image mode" writes the WrOS ISO:
# one MBR partition, FAT32, labelled with the ISO's volume label, holding a copy of the ISO's files.
# usage: rufus-stick.sh ISO OUT.img
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_BUILD_TREE
one_at_a_time
iso="$1"; img="$2"
export NIX_CONFIG="experimental-features = nix-command flakes"
tools=$(cd "$WROS_BUILD_TREE" && nix build --no-link --print-out-paths --inputs-from path:. \
  nixpkgs#xorriso nixpkgs#mtools nixpkgs#parted nixpkgs#dosfstools)
pick() { echo "$tools" | grep -v -- "-man$" | grep -- "$1" | head -1; }
xorriso="$(pick -libisoburn-)/bin/xorriso"; mt="$(pick -mtools-)/bin"
parted="$(pick -parted-)/bin/parted"; mkfs="$(pick -dosfstools-)/bin/mkfs.fat"
tree=$(mktemp -d); part=$(mktemp)
trap 'rm -rf "$tree" "$part"' EXIT
trap 'exit 130' HUP INT TERM
"$xorriso" -osirrox on -indev "$iso" -extract / "$tree" >/dev/null 2>&1
chmod -R u+w "$tree"
rm -f "$img"; truncate -s 2G "$img"
"$parted" -s "$img" mklabel msdos mkpart primary fat32 1MiB 100% set 1 boot on
# The partition starts at 1 MiB; format and fill it in place through mtools' offset syntax.
truncate -s $(( 2048 - 1 ))M "$part"
"$mkfs" -F 32 -n WROS_LIVE "$part" >/dev/null
shopt -s dotglob  # Rufus copies hidden files too
MTOOLS_SKIP_CHECK=1 "$mt/mcopy" -s -i "$part" "$tree"/* ::/
dd if="$part" of="$img" bs=1M seek=1 conv=notrunc status=none
MTOOLS_SKIP_CHECK=1 "$mt/mdir" -i "$img@@1M" ::/ | sed -n '1,20p'
ls -la "$img"
exit; }
