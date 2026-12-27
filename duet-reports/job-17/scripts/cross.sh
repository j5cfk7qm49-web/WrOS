#!/bin/bash
# cross.sh RUNS : each version writes, the others read. Needs rel-base, rel-loro, rel-rusq built.
R=$1; S=/home/claude/scripts/asme.sh; L=/home/claude/logs/cross.txt
bin() { grep -h Executable /home/claude/logs/x-$1-build.log | tail -1 | sed "s/.*(\(.*\))/\1/"; }
declare -A B; for v in base loro; do B[$v]=$(bin $v); echo "$v ${B[$v]}" >> $L; done
for w in base loro; do for r in base loro; do
  D=/home/claude/cross/by-$w; 
  if [ ! -d $D ]; then XENV="WROS_CROSS=$D WROS_CROSS_RUNS=$R" $S /home/claude/x-$w/crates/grimoire-book ${B[$w]} --ignored --nocapture cross_write >> /home/claude/logs/cross-write-$w.log 2>&1; echo "write $w exit $?" >> $L; fi
  XENV="WROS_CROSS=$D WROS_CROSS_RUNS=$R" $S /home/claude/x-$r/crates/grimoire-book ${B[$r]} --ignored --nocapture cross_read > /home/claude/logs/cross-$w-$r.log 2>&1; echo "written by $w, read by $r: exit $? $(grep books /home/claude/logs/cross-$w-$r.log)" >> $L
done; done
