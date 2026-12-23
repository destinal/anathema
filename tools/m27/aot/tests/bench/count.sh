#!/bin/bash
# count.sh QEMU_PID DIR ROUNDS 'SSH COMMAND...' VERSION...   (on the Linux host of a macOS VM) x86 instructions per operation of every case and version,
# from the processor's own counter: only the guest's user mode counts, so the load of the computer hardly matters, unlike with nanoseconds. Keep other
# programs in the guest still (indexing, icons): theirs count too. Each case runs with 60 slices and with none (what starting the program takes); lines
# "version round case instructions checksum" for report.py. ONLY='PART...' in the environment: just the cases with these in their names.
pid=$1 dir=$2 rounds=$3 ssh=$4; shift 4; t=$(mktemp -d); trap 'rm -r "$t"' EXIT
$ssh "for p in kernels calls swiftcalls; do BENCH_OPS=1 $dir/$1/\$p $ONLY | sed s/^/\$p\ /; done" < /dev/null > "$t/cases"
[ -s "$t/cases" ] || { echo "no cases from $dir/$1" >&2; exit 1; }
one() { LC_ALL=C perf stat -x, -e instructions:uG -p "$pid" -- $ssh "BENCH_SLICES=$1 $dir/$2/$3 '=$4'" 2>&1 >"$t/out" < /dev/null | awk -F, '/instructions/ {print $1}'; }
for r in $(seq "$rounds"); do
    while read -r p c ops; do
        for v in "$@"; do
            b=$(one 0 "$v" "$p" "$c"); a=$(one 60 "$v" "$p" "$c"); read -r _ _ sum < "$t/out" || sum=
            if [ -z "$sum" ]; then echo "$v $r $c.FAILED 0 0"; else echo "$v $r $c $(awk -v a="$a" -v b="$b" -v o="$ops" 'BEGIN {printf "%.1f", (a - b) / 60 / o}') $sum"; fi
        done
    done < "$t/cases"
done
