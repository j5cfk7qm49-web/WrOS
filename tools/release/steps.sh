#!/usr/bin/env bash
# NixOS-WSL. Print the driver steps and errors from one named test log in a build folder.
# usage: steps.sh <build name> <attr> [lines]
f="$HOME/build-$1/$(echo "$2" | tr -c 'A-Za-z0-9._-' '_').log"
[ -f "$f" ] || { echo "no log $f"; ls "$HOME/build-$1"; exit 1; }
sed -E 's/^vm-test-run-[a-z-]*> //' "$f" | grep -E '^(installed|installer|live|machine|booted): |^!!!|Error|error:' | grep -v ' # ' | cut -c1-200 | tail -"${3:-25}"
