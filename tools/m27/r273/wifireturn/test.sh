#!/bin/sh
# Runs wifireturn.c on a made-up IOKit and clock, on any PC with clang; then with each rule taken out once, which the test must notice.
set -e
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
try() { "${CC:-clang}" -fblocks -Wall -Werror -Wno-unused -g -fsanitize=address,undefined -I"$1" -o "$1/t" "$1/test.c" && timeout 60 "$1/t"; }
cp *.c *.h "$tmp"; try "$tmp"
missed=0
while IFS='|' read -r what file edit; do
	rm -rf "$tmp/m"; mkdir "$tmp/m"; cp *.c *.h "$tmp/m"
	sed -i.old "$edit" "$tmp/m/$file"
	if cmp -s "$tmp/m/$file" "$file"; then echo "changes nothing: $what"; missed=1
	elif try "$tmp/m" > "$tmp/out" 2>&1; then echo "MISSED: $what"; missed=1
	elif ! grep -q 'not true' "$tmp/out"; then echo "failed without saying why: $what"; head -3 "$tmp/out"; missed=1; fi
done <<'M'
every arrival counts|when.h|s/w->due |= w->left/w->due = 1/
no return counts|when.h|s/w->due |= w->left/w->due = 0/
no gap|when.h|s/if (w->restarted \&\& .*) at/if (0) at/
a card that flaps is not slowed down|when.h|s/w->often++/(void)0/
never quick again|when.h|s/w->often = 0/(void)0/
restart while it is gone|when.h|s/ || !w->here//
restart for each look|when.h|s/	w->due = 0;//
leaving message ignored|wifireturn.c|s/leaving ? leaves(&w, now()) : //
too early looks count|wifireturn.c|s/if (wait_for(&w, t)) return;//
nobody starts airportd|wifireturn.c|s/^	dispatch_after_f(.*start_airportd);//
started while the old one still ends|wifireturn.c|s/ENDED = 6/ENDED = 1/
launchd's event left lying|wifireturn.c|s/^	xpc_set_event_stream_handler/	if (0) &/
M
[ $missed = 0 ] && echo "wifireturn: each rule taken out is noticed"
