#!/bin/bash
# rounds.sh BIN OUT STEP LAST TEST...   chunks of STEP rounds up to LAST, resumable: OUT/done.txt
export TMPDIR=/dev/shm/rounds
bin=$1 out=$2 step=$3 last=$4; shift 4; mkdir -p $out; cd /home/claude/runs/crates/grimoire-book
for ((from=0; from<last; from+=step)); do for t in "$@"; do
  to=$((from+step)); grep -q "^$t $from $to " $out/done.txt 2>/dev/null && continue
  s=$(date +%s); f=$out/${t##*::}-$from.txt
  WROS_BOOK_ALL=1 WROS_BOOK_FROM=$from WROS_BOOK_RUNS=$to WROS_COPY_FROM=$from WROS_COPY_RUNS=$to WROS_NEED_SMALL_DISK=1 nice -n 15 $bin --exact $t --nocapture > $f 2>&1; code=$?
  echo "$t $from $to $code $(($(date +%s)-s))s $(grep -o '[0-9]* of the rounds' $f | head -1)" >> $out/done.txt
done; done
echo "all $last $*" >> $out/done.txt
