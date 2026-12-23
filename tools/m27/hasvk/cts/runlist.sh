#!/bin/bash
# runlist.sh OUT LIST [CHUNK]: runs LIST with ./deqp-vk (VKLIB = the driver library), CHUNK cases a process; a crash or hang costs one case. OUT/result.txt
W=$(cd "$(dirname "$0")" && pwd); O=$W/$1; L=$W/$2; n=${3:-100}; mkdir -p "$O"; cd "$O"; cp "$L" todo; : > crashed; : > log; k=0
while [ -s todo ]; do
	k=$((k+1)); head -n $n todo > now
	timeout ${T:-120} env ${PRE:+$PREVAR=$PRE} ${DEQP:-$W/deqp-vk} --deqp-vk-library-path=$VKLIB --deqp-archive-dir=$W/data --deqp-log-images=disable --deqp-log-shader-sources=disable --deqp-log-decompiled-spirv=disable --deqp-shadercache=disable --deqp-log-filename=$O/$k.qpa --deqp-caselist-file=$O/now > $k.out 2> $k.err; rc=$?; [ $rc -le 1 ] || tail -n 3 $k.err | grep -a -v "core dumped" | cut -c1-250 >> log
	python3 -I $W/left.py $k.qpa now todo $rc >> log
	[ $(wc -l < crashed) -lt ${MAXCRASH:-40} ] || { echo "too many crashes: stopped"; break; }
	[ -z "$HANGS" ] || [ "$(journalctl -k -b --no-pager | grep -c 'GPU HANG')" = "$HANGS" ] || { echo "GPU HANG in chunk $k"; HANGS=$(journalctl -k -b --no-pager | grep -c 'GPU HANG'); H2=$((H2+1)); [ $H2 -lt ${MAXHANG:-10} ] || break; }
done
cat log; python3 -I $W/results.py $L [0-9]*.qpa > result.txt; cut -f2 result.txt | sort | uniq -c
