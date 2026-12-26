#!/usr/bin/env bash
# NixOS-WSL. Boot checks for a WrOS ISO: (1) a stick written the way Rufus's "ISO image mode"
# writes it (FAT32 copy of the files) under UEFI as USB (#132); (2) the ISO as a UEFI CD on SATA (#130).
# usage: iso-checks.sh ISO_STORE_PATH OUTDIR
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_BUILD_TREE
one_at_a_time
. "$here/sync-src.sh"
iso=$(ls "$1"/iso/*.iso); out="$2"
folder_ok "$out" "boot pictures" || exit 1
echo "iso: $iso"
# On the home disk, which has room for it: 2 GB.
stick=$(mktemp -d "$HOME/wros-stick.XXXXXX") || exit 1
trap 'rm -rf "$stick"' EXIT
trap 'exit 130' HUP INT TERM
bash "$here/rufus-stick.sh" "$iso" "$stick/usb.img" 2>&1 | tail -2 \
  || { echo "FAIL: could not make the USB stick" >&2; exit 1; }
empty_folder "$out" "boot pictures" || exit 1
bad=0
MODES=uefi-usb bash "$here/iso-boot-check.sh" "$stick/usb.img" "$out/rufus" 2>&1 | tail -2 || { echo "FAIL: the USB boot check"; bad=1; }
MODES=uefi bash "$here/iso-boot-check.sh" "$iso" "$out/cd" 2>&1 | tail -2 || { echo "FAIL: the CD boot check"; bad=1; }
# Each boot must have run (a serial log), shown no boot failure and reached the live system's sign-in
# prompt. That doesn't show the writing session: the pictures do, for a person, and so do the
# live-session and live-graphical checks.
trouble="emergency|Failed to mount|failure reading|load the kernel|Kernel panic"
for f in "$out/rufus/serial-uefi-usb.log" "$out/cd/serial-uefi.log"; do
  if [ ! -s "$f" ]; then echo "FAIL $f: the boot did not run"; bad=1
  elif grep -a -q -i -E "$trouble" "$f"; then
    echo "FAIL $f:"; grep -a -i -E "$trouble" "$f" | tail -3; bad=1
  elif ! grep -a -q 'login: ' "$f"; then
    echo "FAIL $f: the live system never asked for a sign-in"; bad=1
  else echo "ok $f"; fi
done
exit $bad
exit; }
