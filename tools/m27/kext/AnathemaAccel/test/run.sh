#!/bin/bash
# host test of AnaScanout.h's busy marks: run.sh, prints ok
set -euo pipefail
H=$(cd "$(dirname "$0")" && pwd); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir "$T/IOKit"; printf '#include <stdint.h>\ntypedef int IOReturn;\n' >"$T/IOKit/IOReturn.h"
c++ -std=c++17 -Wall -I"$T" -I"$H/.." -o "$T/t" "$H/busymarks.cpp"
"$T/t"
