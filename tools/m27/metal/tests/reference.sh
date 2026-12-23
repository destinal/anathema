#!/bin/bash
# reference.sh SRC OUTDIR: on a Mac with Apple's own Metal (command line tools are enough), runs our test cases natively
# and writes what its GPU computed, one file per output buffer (compute only, nothing on screen). SRC holds harness/
# (this tree's) and cases/ (tests/gen.py and tests/optable.py, made anywhere). Then, back on the host:
#   tests/optable.py CASES AIRDIR OUTDIR     the op cases with that Mac's answers as the expected values
#   tests/optable.py --save OUTDIR           keeps them as tests/ref/ops.npz
set -euo pipefail
src=${1:?SRC} out=${2:?OUTDIR}
mkdir -p "$out"
clang -fobjc-arc -O1 -Wall -Wno-deprecated-declarations -framework Foundation -framework Metal -o "$out/mtltest" "$src/harness/mtltest.m"
"$out/mtltest" -o "$out" "$src"/cases/*/case.mf > "$out/mtltest.txt" 2>&1 || true
rm "$out/mtltest"
tail -1 "$out/mtltest.txt"
