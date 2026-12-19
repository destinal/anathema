# in the guest: cts-guest.sh LIST OUT [LIMIT]   every case of LIST in as few runs of deqp-vk as possible; one that ends the program (crash) or says
# nothing for LIMIT seconds (hang) is noted and the rest goes on without it. OUT/result.txt: case, tab, result.
L=$1 O=$2 LIM=${3:-40}; mkdir -p "$O"; cp "$L" "$O/left"; : > "$O/result.txt"; r=0
while [ -s "$O/left" ] && [ $r -lt 60 ]; do r=$((r+1)); : > "$O/out.$r"
	./deqp-vk --deqp-caselist-file="$O/left" --deqp-vk-library-path=./libvulkan.1.dylib --deqp-log-images=disable --deqp-log-shader-sources=disable --deqp-shadercache=disable --deqp-log-filename="$O/log.$r.qpa" --deqp-watchdog=disable > "$O/out.$r" 2>> "$O/err.txt" & p=$!
	old=-1 same=0 hung=; while kill -0 $p 2>/dev/null; do s=$(stat -f %z "$O/out.$r"); if [ "$s" = "$old" ]; then same=$((same+1)); else same=0 old=$s; fi; [ $same -lt "$LIM" ] || { hung=1; sample $p 1 -file "$O/hang.$r.txt" > /dev/null 2>&1; kill -9 $p; }; sleep 1; done; wait $p 2>/dev/null; rc=$?
	awk -v h="$hung" -v rc=$rc 'function out(c,x){print c "\t" x; c=""} /^Test case /{split($0,a,"\047"); if(c!="")print c "\tNoResult"; c=a[2]; next} c!="" && /^  (Pass|Fail|NotSupported|QualityWarning|CompatibilityWarning|InternalError|ResourceError|Crash|Timeout|Waiver)/{x=$1; t=$0; sub(/^  [A-Za-z]+ */,"",t); print c "\t" x "\t" t; c=""} END{if(c!="")print c "\t" (h?"Hang":"Crash " rc)}' "$O/out.$r" > "$O/part"
	[ -s "$O/part" ] || { echo "run $r: no case ran (exit $rc)"; tail -3 "$O/out.$r"; break; }
	cat "$O/part" >> "$O/result.txt"; cut -f1 "$O/part" > "$O/ran"; grep -vxFf "$O/ran" "$O/left" > "$O/left2"; mv "$O/left2" "$O/left"; echo "run $r: $(wc -l < "$O/result.txt") done, $(wc -l < "$O/left") left"
done
cut -f2 "$O/result.txt" | sort | uniq -c
