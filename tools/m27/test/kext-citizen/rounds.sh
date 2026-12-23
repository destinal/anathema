#!/bin/bash
# rounds.sh [-n ROUNDS] [-c net|audio|none] [-p PORT] BUNDLE_ID CLASS     (in macOS 27, as root, in a TEST machine: a bad driver panics it)
#
# "Use, unload, load" again and again for one of our kernel drivers, and what each round leaves behind:
#   not unloaded        somebody still holds an object of the driver (asked again for 30 s: a release may come late)
#   did not start       the second start() fails or never happens (loaded once more before it counts)
#   use fails           it came back, but no interrupts arrive or no data moves
#   its memory          what the kernel has on the driver's own account after the unload (zprint): anything but 0 was never freed
#   classes, zones      objects that grew in every round
# The collection must allow it: a driver of the boot collection can only be unloaded if its Info.plist has OSMutableSegmentCopy
# (test collections only, docs/kext-citizenship.md). "unsupported by cache" in the kernel's log means the key is missing.
# net: the driver's interface gets an address, 1000 large pings of its gateway come back at once (without interrupts they take the driver's
# timer to be seen), and with -p (serve.py on the host) files go both ways and their SHA-256 are compared. audio: a system sound plays.
# Detach it when the driver carries your own connection: nohup rounds.sh ... > /tmp/rounds.out 2>&1 &
# The last line is "RESULT ok ..." or "RESULT FAILED ..."; no such line at all: the machine stopped, read its console.
N=10; CHECK=none; PORT=
while getopts n:c:p: o; do case $o in n) N=$OPTARG ;; c) CHECK=$OPTARG ;; p) PORT=$OPTARG ;; *) exit 2 ;; esac; done; shift $((OPTIND - 1))
B=$1; C=$2; [ -n "$C" ] && [ "$(id -u)" = 0 ] || { sed -n '2,19p' "$0"; exit 2; }
T=$(mktemp -d /tmp/rounds.XXXXXX); bad=0; again=0
fail() { echo "  FAILED: $*"; bad=$((bad + 1)); [ -z "$HOLD" ] || { echo "HOLD $bad"; sleep "$HOLD"; }; }      # HOLD=30: time for the host to look at the card
loaded() { kmutil showloaded --list-only -b "$B" 2>/dev/null | grep -qF "$B"; }
there() { ioreg -r -c "$C" -d 1 | grep -q "class $C,"; }
wait_for() { local i; for ((i = 0; i < $1; i++)); do eval "$2" && return 0; sleep 0.5; done; return 1; }
wired() { vm_stat | awk '/wired down/ {print int($4) * 4}'; }
classes() { ioclasscount | awk '$2 == "=" {print $1, $3}' | sort; }
zones() { zprint 2>/dev/null | awk '$2 ~ /^[0-9]+$/ && $7 ~ /^[0-9]+$/ {print $1, $7}' | sort; }       # name, elements in use
own() { zprint 2>/dev/null | awk -v b="$B" '$1 == b {print $NF; f = 1} END {if (!f) print "0K"}'; }     # the driver's own account
ifname() { ioreg -r -c "$C" | sed -n 's/.*"BSD Name" = "\(en[0-9]*\)".*/\1/p' | head -1; }
load() { kmutil load -b "$B" > "$T/load" 2>&1; wait_for 24 there; }
unload() {
	local i
	for ((i = 0; i < 15; i++)); do kmutil unload -b "$B" > "$T/unload" 2>&1; loaded || return 0; sleep 2; done; return 1
}
use() {
	case $CHECK in
	net)	wait_for 40 '[ -n "$(ifname)" ]' || { fail "no network interface"; return; }
		local i=$(ifname) gw p a b u; ifconfig "$i" up; ipconfig getifaddr "$i" > /dev/null || ipconfig set "$i" DHCP
		wait_for 60 'ipconfig getifaddr '"$i"' > /dev/null' || { fail "$i: no address from DHCP: $(ifconfig "$i" | grep -E 'flags|status' | tr -s '\n\t' '  ')"; return; }
		gw=$(ipconfig getoption "$i" router); [ -n "$gw" ] || gw=$(ipconfig getifaddr "$i" | sed 's/[0-9]*$/2/')
		p=$(ping -q -f -c 1000 -s 1400 -t 60 -b "$i" "$gw" 2>&1 | awk '/packets received/ {n = $4} /round-trip/ {split($4, a, "/"); r = a[2]} END {print n + 0, r}')
		echo "  $i $(ipconfig getifaddr "$i"): ${p% *} of 1000 pings, ${p#* } ms on average"; [ "${p% *}" -ge 980 ] || fail "$i loses frames"
		awk -v r="${p#* }" 'BEGIN {exit !(r < 20)}' || fail "$i: frames wait for a timer, not an interrupt"
		[ -n "$PORT" ] || return
		a=$(curl -s -m 90 --interface "$i" -D "$T/h" "http://$gw:$PORT/" -o "$T/blob"; shasum -a 256 "$T/blob" | cut -d' ' -f1); b=$(tr -d '\r' < "$T/h" | awk '/^X-Sum/ {print $2}')
		u=$(curl -s -m 90 --interface "$i" -T "$T/blob" "http://$gw:$PORT/")
		[ -n "$b" ] && [ "$a" = "$b" ] && [ "$u" = "$a" ] && echo "  $(($(stat -f %z "$T/blob") >> 20)) MB each way, checksums equal" || fail "$i: data differs: sent $b, came $a, back $u" ;;
	audio)	afplay -t 2 /System/Library/Sounds/Submarine.aiff 2> "$T/play" || fail "no sound: $(tail -1 "$T/play")" ;;
	esac
}

loaded || kmutil load -b "$B" > /dev/null 2>&1
wait_for 40 there || { echo "RESULT FAILED $B: $C never started"; exit 1; }
for ((r = 1; r <= N; r++)); do
	echo "round $r"; use; m=$(own)
	unload || { fail "not unloaded in 30 s: $(tail -1 "$T/unload")"; dmesg | grep -F "$B" | tail -3; ioclasscount "$C"; break; }
	sleep 1; classes > "$T/c$r"; zones > "$T/z$r"; w=$(wired); echo "  unloaded; its memory $m -> $(own); wired $w KB${last:+ ($((w - last)))}"; last=$w; [ "$r" = 1 ] && first=$w
	load || { again=$((again + 1)); echo "  not started 12 s after the load: once more"; unload && load || { fail "$C did not start again: $(tail -1 "$T/load")"; break; }; }
done
if [ -f "$T/z$N" ]; then
	use; left=$(own)
	echo "classes with more objects after round $N than after round 1 (every: in every round):"
	for ((r = 1; r <= N; r++)); do awk -v r=$r '{print $1, r, $2}' "$T/c$r"; done | awk -v n="$N" '{v[$1, $2] = $3; k[$1]} END {for (c in k) {d = v[c, n] - v[c, 1]; up = 1
		for (r = 2; r <= n; r++) if (v[c, r] <= v[c, r - 1]) up = 0; if (up || d >= n - 1) print "  " c, v[c, 1] + 0, "->", v[c, n], up ? "every" : ""}}' | sort | tee "$T/leaks"
	echo "zones, elements in use:"
	for ((r = 1; r <= N; r++)); do awk -v r=$r '{print $1, r, $2}' "$T/z$r"; done | awk -v n="$N" '{v[$1, $2] = $3; k[$1]} END {for (c in k) {up = 0; for (r = 2; r <= n; r++) if (v[c, r] > v[c, r - 1]) up++
		if (up >= n - 2) print "  " c, v[c, 1] + 0, "->", v[c, n], up "/" n - 1, "rounds"}}' | sort | head -12
	echo "wired after round 1: $first KB, after round $N: $last KB, $(((last - first) / (N - 1))) KB a round"
	[ $again = 0 ] || echo "started only at the second load: $again of $N"
	grep -q "$C.* every" "$T/leaks" && fail "objects of $C are left"
fi
[ $bad = 0 ] && echo "RESULT ok $B: $((r - 1)) rounds" || { echo "RESULT FAILED $B: $bad failures"; exit 1; }
