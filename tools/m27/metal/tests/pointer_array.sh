#!/bin/bash
# SPDX-License-Identifier: MIT
# pointer_array.sh AIR2SPV: pointers to thread and threadgroup memory and to functions, kept in arrays, give valid SPIR-V.
# Needs llvm-as and the SPIR-V tools.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd) t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
llvm-as "$here/pointer_array.ll" -o "$t/k.air"
bad=0
for k in thread group function; do
	"$1" "$t/k.air" $k -o "$t/$k.spv" && spirv-val --target-env vulkan1.3 "$t/$k.spv" || { echo "$k: invalid"; bad=1; }
done
[ $bad = 0 ] && echo "pointers in arrays: ok"
