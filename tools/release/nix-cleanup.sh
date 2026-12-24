#!/usr/bin/env bash
# NixOS-WSL. Remove everything in the Nix store that nothing roots (all earlier rounds' builds, test
# VMs, bundles), old profile generations, and stale build logs; then trim so a sparse disk shrinks.
# Keeps ~/build-* test logs and the copied source trees. Refuses while a build or VM runs.
set -uo pipefail
if pgrep -f 'qemu-system|(^|[ /])nix .*(build|develop|check)|nix-build' >/dev/null; then echo "a build or VM is running; refusing"; exit 1; fi
before=$(df -B1 --output=used / | tail -1)
echo "store before: $(sudo du -sh /nix/store | cut -f1)"
sudo nix-collect-garbage -d 2>&1 | tail -2 || { echo "the clean-up failed" >&2; exit 1; }
nix-collect-garbage -d 2>&1 | tail -1 || { echo "the clean-up failed" >&2; exit 1; }
sudo find /nix/var/log/nix/drvs -type f -mtime +2 -delete 2>/dev/null
after=$(df -B1 --output=used / | tail -1)
echo "store after: $(sudo du -sh /nix/store | cut -f1); freed $(( (before - after) / 1073741824 )) GB"
sudo fstrim -v / 2>&1 | tail -1
df -h / | tail -1
