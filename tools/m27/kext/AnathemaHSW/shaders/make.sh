#!/bin/bash
# make.sh ELK_ASM LINUX_KERNEL: writes hgt_kernels.h. ELK_ASM: Mesa's assembler for old Intel chips (src/intel/compiler/elk,
# meson -Dtools=intel -Dintel-elk=true). LINUX_KERNEL: i915's gt/hsw_clear_kernel.c. Needed only when a shader changes.
set -e
cd "$(dirname "$0")"; T=$(mktemp -d); O=../hgt_kernels.h
{ echo "// Programs for Haswell's execution units: made by shaders/make.sh, don't edit. SPDX-License-Identifier: MIT"
echo "#pragma once"
echo "#include <stdint.h>"
echo "// From Linux's i915, gt/hsw_clear_kernel.c (source: shaders/clear_kernel/hsw.asm). Copyright (c) 2020 Intel Corporation; MIT, notice in hgt.cpp"
echo "static const uint32_t kGrfFill[] = {"; grep -E '^\s0x' "$2"; echo "};"
for k in slm_fill:kSlmFill slm_look:kSlmLook grf_look:kGrfLook copy:kCopy sum:kSum fill:kFill; do
	"$1" -g hsw -t c_literal ${k%:*}.asm -o "$T/x"
	[ $k = slm_look:kSlmLook ] && echo "#ifdef HGT_TESTS"
	echo "// shaders/${k%:*}.asm"; echo "static const uint32_t ${k#*:}[] = {"; grep -E '^\s0x' "$T/x"; echo "};"
done; echo "#endif"; } > $O
rm "$T/x"; rmdir "$T"
