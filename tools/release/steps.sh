#!/usr/bin/env bash
# NixOS-WSL. Print the driver steps and errors from one named test log in a build folder.
# usage: steps.sh <build name> <attr> [lines]
{  # Bash reads all of this before it starts, so changing the file can't change a run.
f="$HOME/build-$1/$(echo "$2" | tr -c 'A-Za-z0-9._-' '_').log"
[ -f "$f" ] || { echo "no log $f"; ls "$HOME/build-$1"; exit 1; }
# A driver line is "[0.53s] machine: starting vm", in colour on a terminal; older drivers gave no time.
sed -E 's/\x1b\[[0-9;]*m//g; s/^vm-test-run-[a-z0-9-]*> //' "$f" | grep -E '^(\[ *[0-9.]+s\] )?([A-Za-z0-9_-]+: |!!!)|Error|error:' | grep -v ' # ' | cut -c1-200 | tail -"${3:-25}"
exit; }
