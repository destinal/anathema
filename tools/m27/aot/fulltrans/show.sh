#!/bin/bash
# show.sh TOOL_A TOOL_B ARM_ROOT REL ADDR   the translation of the function at ADDR (hex) by both builds, as a diff.
# Shows m27aot's output only. Needs an objdump that reads Mach-O (llvm-objdump).
set -euo pipefail
[ $# -eq 5 ] || { sed -n 2,3p "$0"; exit 64; }
w=$(mktemp -d); trap 'rm -rf "$w"' EXIT
for k in 1 2; do
    tool=${!k}
    env M27AOT_X86_FMA=0 "$tool/m27aot" "$3/$4" -o "$w/out$k" --work "$w/$k" --jobs 1 --portable --rt-objs "$tool/rt" \
        --name "${4##*/}" --backend cranelift --no-sign > "$w/log$k" 2>&1 || { tail -3 "$w/log$k"; exit 1; }
    llvm-objdump -d -r --no-show-raw-insn --no-leading-addr --disassemble-symbols="_U_$5" "$w/$k/clif.o" | tail -n +4 > "$w/s$k"
done
diff -U4 "$w/s1" "$w/s2"
