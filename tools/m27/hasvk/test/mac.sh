#!/bin/bash
# mac.sh OUTDIR BUILD: the test programs and libvkdirect.dylib (direct.c) for x86_64 macOS, on Linux. BUILD = the folder hasvk's build.sh filled (its headers, its Mesa).
# In macOS, with the folder's files beside each other: DRIVER=/path/libvulkan_intel_hasvk.dylib NOCHIP=1 ./second
# Needs clang, ld64.lld (LLD 19 or newer), glslangValidator, python3.
set -euo pipefail
s=$(cd "$(dirname "$0")" && pwd); mkdir -p "$1"; o=$(cd "$1" && pwd) w=$(cd "$2/w" && pwd)
cc=(clang -target x86_64-apple-macos13 -isysroot "$w/sdk" -isystem "$w/mesa/include" -fuse-ld=lld -Wno-nullability-completeness -O1)
python3 -I - "$w/mesa/include/vulkan/vulkan_core.h" "$o" <<'P'
import re, sys
n = sorted(set(re.findall(r"VKAPI_CALL (vk\w+)\(", open(sys.argv[1]).read())))
open(sys.argv[2] + "/names.inc", "w").write(f"enum {{ DIRECT_N = {len(n)} }};\nstatic const char *const direct_name[] = {{\n" + "".join(f'"{x}",\n' for x in n) + "};\n")
open(sys.argv[2] + "/jumps.s", "w").write(".text\n" + "".join(f".globl _{x}\n_{x}: jmp *_direct_to+{8 * i}(%rip)\n" for i, x in enumerate(n)))
P
"${cc[@]}" -Wall -dynamiclib -install_name @loader_path/libvkdirect.dylib -I"$o" -o "$o/libvkdirect.dylib" "$s/direct.c" "$o/jumps.s" -framework IOKit -framework CoreFoundation
export LIBVK="$o/libvkdirect.dylib"
for t in second gather pair locmap smallload vertimage layer; do bash "$s/$t.sh" "$o" "${cc[@]}" -w; done
"${cc[@]}" -w -o "$o/fulltest" "$s/fulltest.c" "$LIBVK"
[ -z "${MORE:-}" ] || for f in $MORE; do "${cc[@]}" -w -I"$(dirname "$f")" -o "$o/$(basename "$f" .c)" "$f" "$LIBVK"; done
