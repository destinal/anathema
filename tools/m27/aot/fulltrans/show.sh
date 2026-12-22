#!/bin/bash
# show.sh TOOL_A TOOL_B ARM_ROOT REL ADDR   the translation of the function at ADDR (hex) by both builds, as a diff.
# Shows m27aot's output only. Needs an objdump that reads Mach-O (llvm-objdump).
set -euo pipefail
[ $# -eq 5 ] || { sed -n 2,3p "$0"; exit 64; }
od=$(command -v llvm-objdump || echo objdump)   # a Mac's objdump is LLVM's
w=$(mktemp -d); trap 'rm -rf "$w"' EXIT
for k in 1 2; do
    tool=${!k}
    env M27AOT_X86_FMA=0 "$tool/m27aot" "$3/$4" -o "$w/out$k" --work "$w/$k" --jobs 1 --portable --rt-objs "$tool/rt" \
        --name "${4##*/}" --backend cranelift --no-sign > "$w/log$k" 2>&1 || { tail -3 "$w/log$k"; exit 1; }
    "$od" -d -r --no-show-raw-insn --no-leading-addr --disassemble-symbols="_U_$5" "$w/$k/clif.o" | tail -n +4 |
        sed -E 's/0x[0-9a-f]+ <(_U_[0-9a-f]+)[^>]*>/\1/' > "$w/s$k"   # a jump inside the function: its target moves with any change
done
diff -U4 "$w/s1" "$w/s2"
