#!/usr/bin/env bash
# NixOS-WSL. What is running, and where the space goes.
pgrep -fa 'qemu-system|nix build|nix-daemon .*--' | grep -v pgrep | cut -c1-120 || true
echo "--- filesystem"; df -h / | tail -1
echo "--- big places"
sudo du -sh /nix/store /tmp /var/tmp "$HOME" 2>/dev/null
echo "--- home"; du -sh "$HOME"/* "$HOME"/.cache 2>/dev/null | sort -h | tail -12
echo "--- leftover build dirs in /tmp"; ls -d /tmp/nix-build-* /tmp/nix-shell* 2>/dev/null | wc -l
echo "--- store: dead (collectable) vs total"
nix-store --gc --print-dead 2>/dev/null | wc -l | sed 's/$/ dead paths/'
ls /nix/store | wc -l | sed 's/$/ store entries/'
echo "--- old system generations"; sudo nix-env -p /nix/var/nix/profiles/system --list-generations | tail -5
