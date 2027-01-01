#!/bin/bash
# test.sh: the decision on Linux, then with one mistake at a time, which must be noticed
set -euo pipefail; cd "$(dirname "$0")"; T=$(mktemp -d); trap 'rm -r "$T"' EXIT
one() { nice -n 39 cc -Wall -Wextra -fsanitize=address,undefined -I"$1" -o "$1/t" -x c "$1/test.c" && "$1/t"; }
mkdir "$T/0"; cp when.h test.c "$T/0"; one "$T/0"
n=0; while IFS=@ read -r a b; do n=$((n+1)); mkdir "$T/$n"; cp test.c "$T/$n"
  A=$a B=$b python3 -I -c 'import os,sys; s=open("when.h").read(); a=os.environ["A"]; assert a in s, a; sys.stdout.write(s.replace(a, os.environ["B"], 1))' > "$T/$n/when.h"
  if one "$T/$n" > /dev/null 2>&1; then echo "NOT noticed: $a -> $b"; exit 1; fi
done <<'M'
mmWide < 170@0
pixelsWide < 2048@0
pixelsHigh < 1280@0
> 133@> 100
ppi > 71.5@ppi > 0
ppi < 72.5@ppi < 133
other->pixelsWide == now->pixelsWide@1
other->width * 2 == other->pixelsWide@1
other->height * 2 == other->pixelsHigh;@1;
!now->isDefault ||@
now->width != now->pixelsWide ||@
|| now->height != now->pixelsHigh@
offered &&@
return kKeep;@return kRemember;
offered && !now->isDefault@offered
now->width * 2 == now->pixelsWide && @
&& now->height * 2 == now->pixelsHigh)@)
M
echo "sharp-default: $n mistakes noticed"
