#!/bin/bash
# rounds.sh base|loro RUNS TEST... : the book rounds of job 16, every round played
v=$1 r=$2; shift 2
for t in "$@"; do s=$(date +%s)
XENV="WROS_BOOK_RUNS=$r WROS_BOOK_ALL=1" /home/claude/scripts/asme.sh /home/claude/y-$v/crates/grimoire-book /home/claude/logs/rounds-$v.bin --exact --nocapture --test-threads=1 $t > /home/claude/logs/rounds-$v-$r-${t##*::}.log 2>&1
echo "$v $r ${t##*::} exit $? $(( $(date +%s)-s ))s $(grep -o '^[0-9]* of the rounds.*' /home/claude/logs/rounds-$v-$r-${t##*::}.log | head -1)"; done
