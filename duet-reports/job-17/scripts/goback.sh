#!/bin/bash
# goback.sh WRITER_TREE READER_TREE LABEL : carry on with WRITER, read with READER, for books and Brain
W=$1; R=$2; D=/tmp/goback-$3; rm -rf $D; S=/home/claude/scripts/asme.sh; T=${TGT:-/home/claude/target-loro}; export TGT=$T
XENV="WROS_CARRY_ON=$D/books" $S $W cargo test -p grimoire-book --locked --test old_books -- --ignored carry_on 2>&1 | grep "^test result" | sed "s/^/$3 write books: /"
XENV="WROS_CARRY_ON=$D/brain" $S $W cargo test -p grimoire-brain --features runtime --locked --test old_stores -- --ignored carry_on 2>&1 | grep "^test result" | sed "s/^/$3 write brain: /"
XENV="WROS_OLD_BOOKS=$D/books" $S $R cargo test -p grimoire-book --locked --test old_books 2>&1 | grep -E "^test .*FAILED|^test result|panicked" | sed "s/^/$3 read books: /"
XENV="WROS_OLD_STORES=$D/brain" $S $R cargo test -p grimoire-brain --features runtime --locked --test old_stores 2>&1 | grep -E "^test .*FAILED|^test result|panicked" | sed "s/^/$3 read brain: /"
grep -h -A5 made_with $D/*/expected.json | tr -d '\n'; echo
