#!/bin/bash
# metal.sh STANDIN.so GEN HASVK.so AIR2SPV VKRUN OUT CASES AIR [CASES AIR]...: the Metal translator's compute cases (tools/m27/metal/tests: gen.py's folders, regen.sh's AIR) on a chip that isn't
# there (standin/build.sh, gen7 or gen8), translated as the layer does for that chip. Nothing is computed, so no value is looked at: a case passes when hasvk compiles it and
# the kernel's checker takes its batches. A compiler that aborts, a Vulkan error, a refused batch or no batch at all fails. Linux.
set -uo pipefail
S=$(realpath "$1") g=$2 L=$(realpath "$3") T=$(realpath "$4") V=$(realpath "$5"); mkdir -p "$6"; O=$(realpath "$6"); shift 6
case $g in 8) f=(--split-unaligned=4);; 7) f=(--split-unaligned=4 --no-float16 --no-float64);; *) echo "GEN: 7 or 8"; exit 2;; esac
echo "{\"file_format_version\":\"1.0.0\",\"ICD\":{\"library_path\":\"$L\",\"api_version\":\"1.3.0\"}}" > "$O/icd.json"
unset DISPLAY WAYLAND_DISPLAY
export VK_DRIVER_FILES="$O/icd.json" VK_LOADER_LAYERS_DISABLE='*' MESA_SHADER_CACHE_DISABLE=1 NOCHIP=1
mkdir -p "$O/lib"; cp "$S" "$O/lib/libstandin8.so"      # the name hasvk was linked with
n=0 bad=0 batches=0 none=0
while [ $# -ge 2 ]; do
	for m in "$1"/*/case.mf; do
		c=$(basename "$(dirname "$m")") k=$(awk '$1=="kernel"{print $2}' "$m") b=$(awk '$1=="msl"{sub(/\.metal$/,"",$2);print $2}' "$m")
		[ -s "$2/$b.$k.air" ] || { none=$((none + 1)); continue; }
		n=$((n + 1))
		"$T" "$2/$b.$k.air" "$k" -o "$O/k.spv" -i "$O/k.json" --subgroup 32 "${f[@]}" > "$O/log" 2>&1 || { bad=$((bad + 1)); echo "FAIL $c: not translated: $(tail -1 "$O/log")"; continue; }
		a=(-d 0 -s "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["static_tg"])' "$O/k.json")")
		grep -q '"simd": *1' "$O/k.json" && a+=(-g 32)
		[ ! -s "$O/k.json.const" ] || a+=(-c "$O/k.json.const")
		LD_LIBRARY_PATH="$O/lib" timeout 120 "$V" "${a[@]}" "$m" "$O/k.spv" > "$O/log" 2>&1; r=$?
		x=$(sed -n 's/^CHECK \([0-9]*\) accepted 0 refused.*/\1/p' "$O/log")
		if [ $r -gt 1 ] || [ "${x:-0}" = 0 ]; then bad=$((bad + 1)); echo "FAIL $c: rc $r: $(grep -m1 'REFUSED\|Assertion\|vkrun:' "$O/log" | cut -c1-160)"; else batches=$((batches + x)); fi
	done
	shift 2
done
echo "gen$g: $n cases, $batches batches accepted, $bad failed; $none without AIR. Nothing was computed"
[ $n -gt 0 ] && [ $bad = 0 ]
