#!/bin/bash
# rounds.sh [-n ROUNDS] [-c net|audio|none] BUNDLE_ID CLASS     (in macOS 27, as root, in a TEST machine: a bad driver panics it)
#
# "Use, unload, load" again and again for one of our kernel drivers, and what each round leaves behind:
#   - the unload is refused            somebody still holds an object of the driver ("has 1 instance")
#   - CLASS does not come back         the second start() fails or never happens
#   - the check fails                  it came back, but no interrupts arrive or no data moves
#   - a class of IOKit grows by at least one object in every round: a leak (the last table)
#   - wired memory grows in every round: a leak of plain memory (look at `zones` for which one)
# net: the driver's interface gets an address and 2000 large pings of its gateway come back. audio: a system sound plays.
# Run it detached when the driver carries your own connection: nohup rounds.sh ... > /tmp/rounds.out 2>&1 &
# The last line is "RESULT ok ..." or "RESULT FAILED ..."; no such line at all: the machine stopped, read its console.
N=10; CHECK=none
while getopts n:c: o; do case $o in n) N=$OPTARG ;; c) CHECK=$OPTARG ;; *) exit 2 ;; esac; done; shift $((OPTIND - 1))
B=$1; C=$2; [ -n "$C" ] && [ "$(id -u)" = 0 ] || { sed -n '2,13p' "$0"; exit 2; }
T=$(mktemp -d /tmp/rounds.XXXXXX); bad=0
fail() { echo "  FAILED: $*"; bad=$((bad + 1)); }
loaded() { kmutil showloaded --list-only -b "$B" 2>/dev/null | grep -qF "$B"; }
there() { ioreg -r -c "$C" -d 1 | grep -q "class $C"; }
wait_for() { local i; for ((i = 0; i < $1; i++)); do eval "$2" && return 0; sleep 0.5; done; return 1; }
wired() { vm_stat | awk '/wired down/ {print int($4) * 4}'; }
classes() { ioclasscount | awk '{for (i = 1; i <= NF; i += 1) if ($i == "=") print $(i - 1), $(i + 1)}' | tr -d , | sort; }
zones() { zprint 2>/dev/null | awk 'NF > 6 && $1 !~ /^(zone|-)/ {print $1, $(NF - 4)}' | sort; }

ifname() { ioreg -r -c "$C" | sed -n 's/.*"BSD Name" = "\(en[0-9]*\)".*/\1/p' | head -1; }
use() {
	case $CHECK in
	net)	wait_for 40 '[ -n "$(ifname)" ]' || { fail "no network interface"; return; }
		local i=$(ifname) gw got; ifconfig "$i" up; ipconfig set "$i" DHCP
		wait_for 60 'ipconfig getifaddr '"$i"' > /dev/null' || { fail "$i: no address from DHCP"; return; }
		gw=$(ipconfig getoption "$i" router); [ -n "$gw" ] || gw=$(ipconfig getifaddr "$i" | sed 's/[0-9]*$/2/')
		got=$(ping -q -f -c 2000 -s 1400 -b "$i" "$gw" 2>&1 | awk '/packets received/ {print $4}')
		echo "  $i $(ipconfig getifaddr "$i") pings back ${got:-0} of 2000"; [ "${got:-0}" -ge 1900 ] || fail "$i loses frames" ;;
	audio)	afplay -t 2 /System/Library/Sounds/Submarine.aiff 2> "$T/play" || fail "no sound: $(tail -1 "$T/play")" ;;
	esac
}

loaded || kmutil load -b "$B" > /dev/null 2>&1
wait_for 40 there || { echo "RESULT FAILED $B: $C never started"; exit 1; }
for ((r = 1; r <= N; r++)); do
	echo "round $r"; use
	out=$(kmutil unload -b "$B" 2>&1); wait_for 40 '! loaded' || { fail "not unloaded: $(echo "$out" | tail -1)"; dmesg | grep -F "$B" | tail -3; ioclasscount "$C"; break; }
	sleep 1; classes > "$T/c$r"; zones > "$T/z$r"; w=$(wired); echo "  unloaded, wired $w KB${last:+ ($((w - last)) more than a round ago)}"; last=$w; [ "$r" = 1 ] && first=$w
	kmutil load -b "$B" > /dev/null 2>&1; wait_for 40 there || { fail "$C did not start again"; break; }
done
if [ -f "$T/c$N" ]; then
	use
	echo "objects of a class left by every round, or at least $((N - 1)) more after round $N than after round 1:"
	for ((r = 1; r <= N; r++)); do join -a 1 -a 2 -e 0 -o 0,1.2,2.2 "$T/c1" "$T/c$r" | awk -v r="$r" '{print $1, r, $3}'; done |
		awk -v n="$N" '{v[$1, $2] = $3; k[$1]} END {for (c in k) {d = v[c, n] - v[c, 1]; up = 1; for (r = 2; r <= n; r++) if (v[c, r] <= v[c, r - 1]) up = 0
			if (up || d >= n - 1) print "  " c, v[c, 1], "->", v[c, n], up ? "(every round)" : ""}}' | sort | tee "$T/leaks"
	echo "zones that grew most between round 2 and $N (elements in use):"
	join "$T/z2" "$T/z$N" 2>/dev/null | awk '$2 ~ /^[0-9]+$/ && $3 - $2 >= 8 {print "  " $1, $2, "->", $3, $3 - $2}' | sort -k5 -rn | head -8
	echo "wired after round 1: $first KB, after round $N: $last KB, $(((last - first) / (N - 1))) KB a round"
fi
[ $bad = 0 ] && grep -q 'every round' "$T/leaks" 2>/dev/null && { echo "RESULT ok, but look at the classes above: $B"; exit 0; }
[ $bad = 0 ] && echo "RESULT ok $B: $N rounds" || { echo "RESULT FAILED $B: $bad failures"; exit 1; }
