#!/bin/bash
# test.sh: the kept level's file on Linux, then with one mistake at a time, which must be noticed
set -euo pipefail; cd "$(dirname "$0")"; T=$(mktemp -d)
one() { nice -n 39 cc -Wall -Wextra -fsanitize=address,undefined -I"$1" -o "$1/t" -x c "$1/test.c" && mkdir "$1/d" && "$1/t" "$1/d"; }
mkdir "$T/0"; cp level.h test.c "$T/0"; one "$T/0"
n=0; while IFS=@ read -r a b; do n=$((n+1)); mkdir "$T/$n"; cp test.c "$T/$n"
  A=$a B=$b python3 -I -c 'import os,sys; s=open("level.h").read(); a=os.environ["A"]; assert a in s, a; sys.stdout.write(s.replace(a, os.environ["B"], 1))' > "$T/$n/level.h"
  if timeout 20 bash -c "$(declare -f one); one $T/$n" > /dev/null 2>&1; then echo "NOT noticed: $a -> $b"; exit 1; fi
done <<'M'
v <= kTop@1
i + 1 == n@1
s[i] == '\n'@1
O_RDONLY | O_NOFOLLOW@O_RDONLY
O_NOFOLLOW | O_NONBLOCK@O_NOFOLLOW
    unlink(t);@
stored = v;@;
if (good && @if (
M
echo "level: $n mistakes noticed"; rm -r "$T"
