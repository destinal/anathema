#!/bin/bash
# mtlref.sh MTLREF OUT [ARGS...]: runs harness/mtlref to its end, going on after a case that crashes or hangs (each is a
# line in OUT)
bin=$1 out=$2; shift 2
start=0
: >"$out"
while :; do
	"$bin" -s $start "$@" >"$out.part" 2>>"$out.err"
	cat "$out.part" >>"$out"
	n=$(sed -n 's/^CRASH \([0-9]*\) .*/\1/p; s/^HANG \([0-9]*\) .*/\1/p' "$out.part" | tail -1)
	[ -n "$n" ] || break
	start=$((n + 1))
done
rm -f "$out.part"
tail -1 "$out"
