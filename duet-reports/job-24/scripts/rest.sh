#!/bin/bash
# rest.sh DIR LOGDIR : step 3 on one checkout
cd $1; L=$2; mkdir -p $L
r(){ n=$1; shift; s=$(date +%s); "$@" > $L/$n.txt 2>&1; echo "$n exit=$? $(( $(date +%s)-s ))s" >> $L/status.txt; }
r fmt cargo fmt --all -- --check
r check-wros python3 tools/check-wros.py
r nix-gates bash tools/nix-gates.sh
r clippy cargo clippy --locked --workspace --all-targets -- -D warnings
r clippy-nodefault cargo clippy --locked -p grimoire-tui --all-targets --no-default-features -- -D warnings
r workspace cargo test --locked --workspace --no-fail-fast
r driven cargo test --no-default-features --features test-driver,pty-qa --test driven --locked
r old-books cargo test --locked -p grimoire-book --test old_books
r old-stores cargo test --locked -p grimoire-brain --test old_stores
echo finished >> $L/status.txt
