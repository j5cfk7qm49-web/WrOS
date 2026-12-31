#!/bin/bash
# rounds.sh SRC OUT FROM TO : each of job 16's twelve tests, FROM..TO, resumable (OUT/done.txt)
export CARGO_TARGET_DIR=/home/claude/opt-target CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_TEST_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=true
src=$1 out=$2 from=$3 to=$4; export TMPDIR=/dev/shm/rounds; mkdir -p $TMPDIR $out; cd $src
exe(){ cargo test --locked -p $1 --lib --no-run --message-format=json 2>/dev/null | python3 -c 'import sys,json
for l in sys.stdin:
  d=json.loads(l)
  if d.get("executable") and d.get("profile",{}).get("test") and "lib" in d["target"]["kind"]: print(d["executable"])' | tail -1; }
B=$(exe grimoire-book) C=$(exe grimoire-copy); echo "book $B copy $C" >> $out/bins.txt
one(){ bin=$1 dir=$2 t=$3; grep -q "^$t $from $to 0 " $out/done.txt 2>/dev/null && return
  s=$(date +%s); f=$out/${t##*::}-$from.txt
  (cd $src/crates/$dir && WROS_BOOK_ALL=1 WROS_BOOK_FROM=$from WROS_BOOK_RUNS=$to WROS_COPY_FROM=$from WROS_COPY_RUNS=$to WROS_NEED_SMALL_DISK=1 $bin --exact $t --nocapture) > $f 2>&1; code=$?
  echo "$t $from $to $code $(($(date +%s)-s))s | $(grep -oE '[0-9]+ of the rounds' $f | head -1) | $(grep -oE '[0-9]+ passed; [0-9]+ failed' $f | tail -1)" >> $out/done.txt; }
$B --list 2>/dev/null | grep -E 'sim' > $out/list.txt
for t in judge::sim::a_forgotten_history_loses_no_words judge::sim::two_devices_lose_nothing_and_never_choose_alone judge::sim::power_cuts_and_shortened_histories_lose_nothing judge::sim::three_devices_lose_nothing_and_never_choose_alone; do one $B grimoire-book $t; done
for t in $(grep -oE '^judge::sim::(more|disk)::[a-z_:]+(lose|loses)_nothing' $out/list.txt | sort -u); do one $B grimoire-book $t; done
$C --list 2>/dev/null | grep -oE '^[a-z_:]*random_weeks[a-z_]*' | while read t; do one $C grimoire-copy $t; done
echo "all $from $to" >> $out/done.txt
