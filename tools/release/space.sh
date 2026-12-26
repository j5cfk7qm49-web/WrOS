#!/usr/bin/env bash
# NixOS-WSL. What is running, and where the space goes.
{  # Bash reads all of this before it starts, so changing the file can't change a run.
pgrep -fa 'qemu-system|nix build|nix-daemon .*--' | grep -v pgrep | cut -c1-120 || true
echo "--- filesystem"; df -h / | tail -1
echo "--- big places"
sudo du -sh /nix/store /tmp /var/tmp "$HOME" 2>/dev/null
echo "--- home"; du -sh "$HOME"/* "$HOME"/.cache 2>/dev/null | sort -h | tail -12
echo "--- leftover build dirs in /tmp"; ls -d /tmp/nix-build-* /tmp/nix-shell* 2>/dev/null | wc -l
echo "--- store: dead (collectable) vs total"
if dead=$(nix-store --gc --print-dead 2>&1); then grep -c '^/nix/store/' <<< "$dead" | sed 's/$/ dead paths/'
else echo "could not ask the store: $(tail -1 <<< "$dead")"; fi
ls /nix/store | wc -l | sed 's/$/ store entries/'
echo "--- old system generations"; sudo nix-env -p /nix/var/nix/profiles/system --list-generations | tail -5
exit; }
