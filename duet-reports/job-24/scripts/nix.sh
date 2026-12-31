#!/bin/bash
# nix.sh : the six builds, one after another, then the whole system
export NIX_REMOTE=daemon; cd /home/claude/wros; L=/home/claude/logs/nix; mkdir -p $L
b(){ n=$1; grep -q "^$n exit=0" $L/status.txt 2>/dev/null && return; s=$(date +%s); nix build --no-link --print-out-paths -L .#$2 > $L/$n.txt 2>&1; echo "$n exit=$? $(( $(date +%s)-s ))s free=$(df -h --output=avail / | tail -1)" >> $L/status.txt; }
b grimoire grimoire
while pgrep -f bin/rounds.sh >/dev/null; do sleep 5; done  # the suites have time limits: not beside the rounds
for c in rust-suite rust-suite-no-audio rust-driven-suite python-suite app-suite; do b $c checks.x86_64-linux.$c; done
b toplevel nixosConfigurations.wros.config.system.build.toplevel
echo finished >> $L/status.txt
