#!/bin/bash
# full.sh WORKTREE LABEL TARGET : fmt, clippy, Brain qualification tests, workspace tests
W=$1; L=/home/claude/logs/$2; export TGT=$3; mkdir -p $L; chown claude $L; chown -R claude:claude $W
S=/home/claude/scripts/asme.sh
H=/home/claude/homes/$2; mkdir -p $H; cp /home/claude/.gitconfig $H/ ; sed -i '/gpgsign\|signingkey\|program/d;/\[gpg/d;/format/d' $H/.gitconfig; chown -R claude $H
run() { n=$1; shift; s=$(date +%s); XENV="HOME=$H WROS_PDFIUM_LIB=/home/claude/pdfium/pypdfium2_raw/libpdfium.so $EXTRA" $S $W "$@" > $L/$n.log 2>&1; echo "$n exit $? $(( $(date +%s)-s ))s" >> $L/summary.txt; }
: > $L/summary.txt; git -C $W rev-parse HEAD >> $L/summary.txt
run fmt cargo fmt --all --check
run build-page cargo build --locked -p wros-page
run build cargo test --workspace --locked --no-run
run ws cargo test --workspace --locked --no-fail-fast
run brainq cargo test -p grimoire-brain --features qualification --locked --no-fail-fast
run clippy cargo clippy --workspace --all-targets --locked -- -D warnings
echo done >> $L/summary.txt
