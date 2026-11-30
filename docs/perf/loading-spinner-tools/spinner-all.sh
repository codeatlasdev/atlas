#!/bin/bash
# spinner-all.sh <bin dir with base, fix, atlas-base, atlas-fix>: alternated windows, base then fix, 3 reps of the waiting chat and the starting service, then the idle chat
cd "$(dirname "$0")"; B=$1
for rep in 1 2 3; do
  for c in chat-waiting service-starting; do
    for v in base fix; do ./spinner.sh $B/$v $B/atlas-$v $c spinner.jsonl "variant=$v rep=$rep"; done
  done
done
for v in base fix; do ./spinner.sh $B/$v $B/atlas-$v chat-ready spinner.jsonl "variant=$v rep=1"; done
