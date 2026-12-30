#!/bin/bash
# seeds.sh BIN OUT TIMES SEED...   play the round of each seed, TIMES times, in every kind of random play
export TMPDIR=/dev/shm/rounds WROS_BOOK_ALL=1 WROS_NEED_SMALL_DISK=1; mkdir -p $TMPDIR $2
bin=$1 out=$2 times=$3; shift 3; cd /home/claude/runs/crates/grimoire-book
kinds="judge::sim::two_devices judge::sim::three_devices judge::sim::power_cuts judge::sim::a_forgotten judge::sim::more::scenes_cut judge::sim::more::chapters_that judge::sim::more::words_in judge::sim::more::long_scenes judge::sim::disk::folders_and judge::sim::disk::a_disk"
for seed in "$@"; do
  grep -q "^$seed " $out/seeds.txt 2>/dev/null && continue
  n=$(((seed-1)/7919)); bad=0; played=0
  for ((i=0;i<times;i++)); do
    WROS_BOOK_FROM=$n WROS_BOOK_RUNS=$((n+1)) nice -n 12 $bin $kinds > $out/seed-one.txt 2>&1
    played=$((played+$(grep -c "^test judge" $out/seed-one.txt)))
    if grep -q "of the rounds" $out/seed-one.txt; then bad=$((bad+1)); cp $out/seed-one.txt $out/seed-$seed-$i.txt; fi
  done
  echo "$seed round $n times $times kinds-played $played with-a-fault $bad" >> $out/seeds.txt
done
