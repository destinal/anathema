#!/bin/sh
# Makes MartianMono87.ttf: Martian Mono (SIL Open Font License 1.1, ../../../../../../installers/linux/fonts/
# OFL-martian-mono.txt) fixed at 87 percent width and regular weight. The brand kit sets machine text at that
# width; the toolkit this installer draws with cannot move a variable font along its axes, so the instance is
# made here once. It is renamed, as the licence asks of a modified version. Needs fonttools.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$here/../../../../../../installers/linux/fonts
python3 - "$src/MartianMono.ttf" "$here/MartianMono87.ttf" <<'PY'
import sys
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
f = TTFont(sys.argv[1])
f = instancer.instantiateVariableFont(f, {"wdth": 87, "wght": 400})
for rec in f["name"].names:
    if rec.nameID in (1, 4, 16):
        rec.string = "Martian Mono 87"
    elif rec.nameID == 6:
        rec.string = "MartianMono87-Regular"
    elif rec.nameID == 3:
        rec.string = "Martian Mono 87: width 87 instance for the Anathema installer"
f.save(sys.argv[2])
PY
cp "$src/OFL-martian-mono.txt" "$here/OFL-martian-mono.txt"
ls -l "$here"
