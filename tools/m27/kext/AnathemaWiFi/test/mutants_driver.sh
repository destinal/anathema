#!/bin/bash
# each protection of the Intel driver's receive path taken out once: test_attack or fuzz_driver has to notice. OBJS: the C files' objects, INC: forward.sh's folder
set -e
cd "$(dirname "$0")/.."
m=$(mktemp -d); trap 'rm -rf "$m"' EXIT
mkdir -p "$m/a/b"; cp -r src include "$m/a/"; mkdir -p "$m/a/test"; cp -r test/host "$m/a/test/"
bad=0
try() { # NAME FILE OLD NEW
	cp "$2" "$m/a/$2"
	python3 -I - "$m/a/$2" "$3" "$4" <<'P'
import sys
p, a, b = sys.argv[1:]; s = open(p).read()
assert s.count(a) >= 1, "nothing to change: " + a
open(p, "w").write(s.replace(a, b, 1))
P
	for t in test_attack fuzz_driver; do
		clang++ -std=gnu++17 -g -O1 -fsanitize=address,undefined -fno-access-control -w -I"$INC" -Isrc/crypto -I"$m/a/src/iwl" "$m/a/test/host/$t.cpp" $OBJS -o "$m/$t"
	done
	if ASAN_OPTIONS=detect_leaks=0 "$m/test_attack" >/dev/null 2>&1 && ASAN_OPTIONS=detect_leaks=0 "$m/fuzz_driver" 6000 1 >/dev/null 2>&1; then echo "NOT caught: $1"; bad=1; else echo "caught: $1"; fi
	cp "$2" "$m/a/$2"
}
B=src/iwl/IwlBackend.cpp
try "a waiting frame's number" src/iwl/rx_ba.h 'return b->sns[i] != sn;' 'return i != (sn & b->r.mask);'
try "replay check" $B 'if (!fresh) {' 'if (0) {'
try "frames in clear" $B '} else if (keysSet) {' '} else if (0) {'
try "failed decryption" $B 'if (!(status & IWL_RX_MPDU_STATUS_DECRYPTED) || !(status & IWL_RX_MPDU_STATUS_MIC_OK) ||' 'if ('
try "fragments" $B 'if ((fc & 0x0400) || (le16(f + 22) & 0x000f) ||' 'if ('
try "a-msdus" $B 'if (!ANX_WIFI_AMSDU && (part >= 0' 'if (0 && (part >= 0'
try "a-msdu answer" $B 'ANX_BA_WINDOW), ANX_WIFI_AMSDU)' 'ANX_BA_WINDOW), 1)'
try "clear frames in the window" $B '(status & ok) == ok : openNet' '(status & ok) == ok : !keysSet'
try "undecrypted frames in the window" $B '? (status & ok) == ok : openNet' '? true : openNet'
try "replay of a waiting frame" src/iwl/rx_ba.h 'if (!idx && anx_rx_ba_waits(b, sn, pn)) {' 'if (0) {'
try "old packet number before the window" $B 'if (old) {' 'if (0) {'
try "answers nobody waits for" $B 'if (answerWanted != (sub == 0x30 ? 0x10 : sub)) {' 'if (0) {'
try "end of a wait" $B '|| nowMs() >= end)' ')'
try "log lines" $B 'return baSaid < 16 && ++baSaid;' 'return true;'
try "session ends with its network" $B 'anx_rx_ba_stop(&b->rxBa, 0, nullptr, nullptr);' ''
try "packet numbers start anew" $B 'anx_ccmp_replay_reset(&rxPtk, 0);
			IOSimpleLockUnlock' 'IOSimpleLockUnlock'
exit $bad
