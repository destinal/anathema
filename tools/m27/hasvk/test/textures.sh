#!/bin/bash
# textures.sh STANDIN.so GEN HASVK.so AIR2SPV METAL OUT AIR WANT: the Metal layer's textures and samplers with fixed bindings (METAL/harness/bindtest.sh, its AIR from
# regen.sh, WANT from its run on lavapipe) on a chip that isn't there (standin/build.sh, gen7 or gen8), translated as the layer does for that chip. Nothing is
# computed, so no value is looked at: a case passes when hasvk compiles it and the kernel's checker takes every batch. Linux.
# ALSO: more options for air2spv
set -uo pipefail
S=$(realpath "$1") g=$2 L=$(realpath "$3") T=$(realpath "$4") M=$(realpath "$5") A=$(realpath "$7") W=$(realpath "$8"); mkdir -p "$6"; O=$(realpath "$6")
case $g in 8) f="--split-unaligned=4";; 7) f="--split-unaligned=4 --no-float16 --no-float64";; *) echo "GEN: 7 or 8"; exit 2;; esac
mkdir -p "$O/lib" "$O/bin" "$O/t"; cp "$S" "$O/lib/libstandin8.so"      # the name hasvk was linked with
echo "{\"file_format_version\":\"1.0.0\",\"ICD\":{\"library_path\":\"$L\",\"api_version\":\"1.3.0\"}}" > "$O/icd.json"
for p in vkrun vkdraw; do
	gcc -O2 -o "$O/bin/$p.real" "$M/harness/$p.c" -lvulkan -lm || exit 2
	cat > "$O/bin/$p" <<X
#!/bin/bash
# the values are nobody's: only what the compiler, Vulkan and the kernel's checker say counts
echo "$p \$*" >> "$O/cmds"; unset DISPLAY WAYLAND_DISPLAY; export VK_DRIVER_FILES="$O/icd.json" VK_LOADER_LAYERS_DISABLE='*' MESA_SHADER_CACHE_DISABLE=1 NOCHIP=1 LD_LIBRARY_PATH="$O/lib"
x=\$(timeout 120 "$O/bin/$p.real" "\$@" 2>&1); r=\$?
n=\$(sed -n 's/^CHECK \([0-9]*\) accepted 0 refused.*/\1/p' <<< "\$x"); echo "\$x" >> "$O/all.log"
if [ \$r -le 1 ] && [ "\${n:-0}" != 0 ]; then echo "\$n" >> "$O/batches"; echo "PASS \$n batches"
else echo "FAIL rc \$r: \$(grep -m1 'REFUSED\|Assertion\|vkrun:\|vkdraw:' <<< "\$x" | cut -c1-160)"; fi
X
	chmod +x "$O/bin/$p"
done
: > "$O/batches"; : > "$O/all.log"; : > "$O/cmds"      # cmds: to run the same in macOS
AIR=$A AIR2SPV=$T VKRUN=$O/bin/vkrun VKDRAW=$O/bin/vkdraw OUT=$O/t FLAGS="$f --subgroup 32 ${ALSO:-}" bash "$M/harness/bindtest.sh" 0 "$W" > "$O/log" 2>&1
# bd_past looks at the values itself; here it counts like the others
x=$(cat "$O/t/bd_past.log" 2>/dev/null); sed -i "s/^FAIL bd_past: 0 of 128 .*/${x%% batches*} batches bd_past fixed/" "$O/log"
cat "$O/log"; n=$(grep -c '^PASS' "$O/log")
echo "gen$g: $n cases, $(awk '{s += $1} END {print s + 0}' "$O/batches") batches accepted, $(grep -c '^FAIL' "$O/log") failed, $(grep -c '^REFUSED' "$O/log") that the translator must refuse. Nothing was computed"
! grep -q '^FAIL\|REFUSED at' "$O/log" && [ "$n" -gt 0 ]
