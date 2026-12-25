#!/usr/bin/env bash
# NixOS-WSL. Boot a built WrOS ISO in QEMU, once with UEFI (OVMF) and once with legacy BIOS,
# and save pictures of the boot menus and of the live session it starts.
# usage: iso-boot-check.sh ISO OUTDIR      (pictures: OUTDIR/*.png, serial logs: OUTDIR/serial-*.log)
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_BUILD_TREE
one_at_a_time
iso="$1"; out="$2"
mkdir -p "$out"
export NIX_CONFIG="experimental-features = nix-command flakes"
tools=$(nix build --no-link --print-out-paths --inputs-from "$WROS_BUILD_TREE" \
  nixpkgs#qemu_kvm nixpkgs#OVMF.fd nixpkgs#netpbm nixpkgs#socat 2>"$out/tools.err") || { cat "$out/tools.err"; exit 1; }
# Only the printed outputs: with stderr mixed in, a fresh store's "will be fetched" list was read
# as the tools, and the check silently didn't start ("missing ...qemu-system-x86_64", rc20-rc31).
pick() { echo "$tools" | grep '^/nix/store/' | grep -- "$1" | head -1; }
qemu="$(pick -qemu-)/bin/qemu-system-x86_64"
ovmf="$(pick -OVMF-)/FV/OVMF.fd"
pnmtopng="$(pick -netpbm-)/bin/pnmtopng"
socat="$(pick -socat-)/bin/socat"
for f in "$qemu" "$ovmf" "$pnmtopng" "$socat"; do [ -e "$f" ] || { echo "missing $f"; exit 1; }; done
# From in there, so no name given to QEMU has a space or a comma in it: its monitor splits commands at
# spaces, and its options split at commas (,, is one comma).
iso=$(realpath -- "$iso") && cd "$out" || exit 1
iso=${iso//,/,,}; out=.
# WSL gives it back to root whenever it likes.
[ -r /dev/kvm ] && [ -w /dev/kvm ] || sudo chown "$(id -u)" /dev/kvm

# Stopped early, this takes the machine it started down with it.
pid=
trap '[ -z "$pid" ] || kill "$pid" 2>/dev/null' EXIT
trap 'exit 130' HUP INT TERM

picture() {  # picture SOCKET NAME: what the screen shows now; it fails if the machine has stopped
  echo "screendump $out/$2.ppm" | "$socat" - "UNIX-CONNECT:$1" >/dev/null && sleep 1 &&
    "$pnmtopng" "$out/$2.ppm" > "$out/$2.png" 2>/dev/null && rm -f "$out/$2.ppm"
}

boot() {  # boot MODE SECONDS-SHOTS...   (fails if the machine stopped early or a picture is missing)
  local mode="$1"; shift
  local mon="$out/monitor-$mode.sock"
  local fw=()
  # A CD drive on SATA, as in laptops: QEMU's default IDE one (-cdrom) can't be read by GRUB
  # under UEFI at all (#130, closed: QEMU's fault), so a check on it only ever failed.
  # shellcheck disable=SC2054  # commas belong to QEMU's options
  local media=(-drive "if=none,id=cd,media=cdrom,format=raw,readonly=on,file=$iso"
               -device ahci,id=ahci -device ide-cd,bus=ahci.0,drive=cd,bootindex=0)
  case "$mode" in uefi*) fw=(-bios "$ovmf") ;; esac
  # *usb: the ISO as a USB stick (it is a hybrid image), the way a laptop boots it.
  # shellcheck disable=SC2054
  case "$mode" in
    *usb) media=(-drive "if=none,id=stick,format=raw,readonly=on,file=$iso"
                 -device qemu-xhci -device usb-storage,drive=stick,bootindex=0) ;;
  esac
  rm -f "$mon"
  # The ISO writes nothing to a serial port after its boot menu. This asks its systemd, from outside,
  # for a sign-in prompt there, so the serial log shows whether the live system started.
  local prompt=(-smbios "type=11,value=io.systemd.credential:getty.ttys.serial=ttyS0")
  "$qemu" -enable-kvm -m 2048 -smp 2 "${fw[@]}" "${media[@]}" "${prompt[@]}" -vga "${VGA:-std}" -display none \
    -nic none -monitor "unix:$mon,server,nowait" -serial "file:$out/serial-$mode.log" &
  pid=$!
  local elapsed=0 failed=0
  for at in "$@"; do
    sleep $(( at - elapsed )); elapsed=$at
    if picture "$mon" "$mode-${at}s"; then echo "$mode: picture at ${at}s"
    else echo "$mode: no picture at ${at}s"; failed=1; fi
  done
  if [ "$mode" != bios ]; then
    # The second text console: a login prompt there means the system is up.
    echo "sendkey ctrl-alt-f2" | "$socat" - "UNIX-CONNECT:$mon" >/dev/null
    sleep 3
    picture "$mon" "$mode-tty2" || { echo "$mode: no picture of the second console"; failed=1; }
  fi
  echo quit | "$socat" - "UNIX-CONNECT:$mon" >/dev/null 2>&1
  local left=30
  while kill -0 "$pid" 2>/dev/null && [ "$left" -gt 0 ]; do sleep 1; left=$(( left - 1 )); done
  if [ "$left" = 0 ] && kill -9 "$pid" 2>/dev/null; then echo "$mode: QEMU did not stop"; fi
  wait "$pid" 2>/dev/null || { echo "$mode: QEMU failed"; failed=1; }
  pid=
  return "$failed"
}

# The menus wait 10 seconds before starting the default entry. MODES picks which to run.
bad=0
for mode in ${MODES:-bios uefi uefi-usb}; do
  case "$mode" in
    bios) boot bios 5 || bad=1 ;;
    *) boot "$mode" 3 6 40 75 || bad=1 ;;  # the live session is up by 40 s; 75 s is the margin
  esac
done
ls -la "$out"
exit "$bad"
exit; }
