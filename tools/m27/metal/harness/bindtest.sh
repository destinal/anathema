#!/bin/bash
# bindtest.sh DEVICE [WANTDIR]: the texture fixtures (fixtures/msl/bindings.metal) through the bindless arrays and with
# fixed bindings (air2spv --fixed, for devices without descriptor indexing). Both must give the same results; with
# WANTDIR (the OUT/want of a run on another device) only fixed bindings run and are compared with that.
#   AIR (folder of bindings.*.air), AIR2SPV, VKRUN, VKDRAW, OUT; FLAGS more air2spv options (--subgroup 1 --no-float64 ...)
set -uo pipefail
dev=${1:?DEVICE}; given=${2:-}
OUT=$(realpath -m "${OUT:?}"); AIR=$(realpath "$AIR"); mkdir -p "$OUT/want"
[ -z "$given" ] || cp "$given"/* "$OUT/want/"
w=want # the manifests name files relative to themselves
bad=0
hangs() { journalctl -k -b --no-pager 2>/dev/null | grep -c 'GPU HANG' || true; }
h0=$(hangs)
stop() { [ "$(hangs)" = "$h0" ] || { echo "GPU HANG at $1: stopped"; exit 9; }; }
say() { echo "$1"; case "$1" in PASS*|REFUSED*) ;; *) bad=$((bad + 1));; esac; }
tr() { "$AIR2SPV" "$AIR/$1.air" "${1#*.}" -o "$2.spv" -i "$2.json" "${@:3}" ${FLAGS:-} 2> "$2.err" && spirv-val --target-env vulkan1.3 "$2.spv" 2>> "$2.err"; }
have() { command -v spirv-val > /dev/null || spirv-val() { :; }; }
have
case_() { # KERNEL[:VARIANT] BYTES MANIFEST-LINES
	local n=${1/:/_} f=${1%:*} bytes=$2 k="$OUT/${1/:/_}"
	mf() { echo "kernel $f"; echo "threads 8 8 1"; echo "tg 8 8 1"; [ "$bytes" = 0 ] || echo "buffer 0 out $bytes $w/$n.0 ${KIND:-f32 0.004}"; echo "$3" | sed "s#@#$w/$n.t#"; }
	mf "$@" > "$k.mf"
	if [ -z "$given" ]; then
		tr bindings.$f "$k.a" || { say "FAIL $n: $(tail -1 "$k.a.err")"; return; }
		head -c "$bytes" /dev/zero > "$OUT/$w/$n.0"; echo "$3" | sed -n 's/.*@\([0-9]*\)$/\1/p' | while read -r s; do : > "$OUT/$w/$n.t$s"; done
		"$VKRUN" -d "$dev" -b "$k.a.json.bind" -o "$OUT/$w/$n" "$k.mf" "$k.a.spv" > "$k.a.log" 2>&1; stop $n
		[ "$bytes" = 0 ] || [ "$(od -An -tx1 -v "$OUT/$w/$n.0" | command tr -d ' \n0' | wc -c)" -gt 6 ] || say "FAIL $n: the bindless run gave nothing: $(tail -1 "$k.a.log")"
	fi
	tr bindings.$f "$k.b" --fixed --no-storage-read || { say "${4:-FAIL} $n fixed: $(tail -1 "$k.b.err")"; return; }
	say "$("$VKRUN" -d "$dev" -b "$k.b.json.bind" "$k.mf" "$k.b.spv" 2>&1 | grep -v 'MESA-INTEL' | tail -3 | sort -r | paste -sd' ') $n fixed ($(grep -c ^binding "$k.b.json.bind") bindings)"; stop $n
}
case_ bd_sample 4096 "texture 0 2d rgba8 8 8 1 1
texture 6 2d rgba16f 16 16 1 3
sampler 0 nearest clamp
sampler 5 linear repeat"
case_ bd_kinds 5120 "texture 1 2darray rgba8 8 8 2 1
texture 2 3d rgba8 8 8 4 1
texture 3 cube rgba8 8 8 1 1
texture 4 2d depth32f 8 8 1 1
texture 5 2d r32ui 8 8 1 1
sampler 2 nearest clamp"
KIND="i32 0" case_ bd_query 32 "texture 0 2d rgba8 8 6 1 3
texture 2 2darray rgba8 5 5 3 1"
case_ bd_write 0 "texture 0 2d rgba8 8 8 1 1
texture 9 2d rgba8 8 8 1 2 @9"
for t in rgba8 rgba16f; do # rgba16f: Haswell loses 64 and 128-bit typed writes where the sampler has the same lines in L3 (storage surfaces must bypass L3)
case_ bd_rw:$t 0 "texture 0 2d $t 8 8 1 1
texture 1 2d $t 8 8 1 1 @1"
done
A="texture 2 2d rgba8 8 8 1 1
texture 3 2d rgba8 8 8 1 1
texture 4 2d rgba8 8 8 1 1
texture 5 2d rgba8 8 8 1 1"
case_ bd_array 1024 "$A"
case_ bd_dynamic 1024 "$A" REFUSED
case_ bd_buffer 1024 "texture 0 buffer rgba32f 64 1 1 1
texture 1 buffer rgba32f 64 1 1 1 @1"
# a strip with textures in both stages
printf 'texture 0 2d rgba8 16 16 1 1\ntexture 3 2d rgba8 8 8 1 1\nsampler 0 linear clamp\nsampler 1 nearest repeat\n' > "$OUT/draw.mf"
draw() { # SUFFIX, air2spv options, vkdraw options
	tr bindings.bd_vs "$OUT/vs.$1" $2 && tr bindings.bd_fs "$OUT/fs.$1" $2 --vs "$AIR/bindings.bd_vs.air" bd_vs || { say "FAIL draw: $(tail -1 "$OUT/fs.$1.err")"; return; }
	say "$(cd "$OUT" && "$VKDRAW" -d "$dev" -m "$OUT/draw.mf" "$OUT/vs.$1.json.bind" "$OUT/fs.$1.json.bind" $3 -e bd_vs bd_fs "$OUT/vs.$1.spv" "$OUT/fs.$1.spv" 2>&1 | tail -1) ${2:-bindless}"; stop draw
}
[ -n "$given" ] || draw a "" "-o $OUT/$w/draw"
draw b "--fixed --no-storage-read" "-x $w/draw"
echo "$bad failed, hangs $h0 -> $(hangs)"
exit $((bad > 0))
