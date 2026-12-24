#!/bin/bash
# each of these mistakes in rx_ba.h and amsdu.h has to be caught by test_rx_ba.c
cd "$(dirname "$0")/.."; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT; missed=0; n=0
m() { # FILE FROM TO
	mkdir -p "$t/src/mlme" "$t/src/iwl" "$t/test"; cp src/mlme/*.h "$t/src/mlme/"; cp src/iwl/rx_ba.h "$t/src/iwl/"; cp test/test_rx_ba.c "$t/test/"
	python3 -I - "$t/src/$1" "$2" "$3" <<'P' || { echo "no such text: $2"; missed=$((missed+1)); return; }
import sys
s = open(sys.argv[1]).read(); assert sys.argv[2] in s; open(sys.argv[1], "w").write(s.replace(sys.argv[2], sys.argv[3], 1))
P
	n=$((n+1)); clang -w -O1 -g -fsanitize=address,undefined "$t/test/test_rx_ba.c" -o "$t/x" && ! timeout 60 "$t/x" >/dev/null 2>&1 || { echo "MISSED: $1: $2 -> $3"; missed=$((missed+1)); }
}
R=iwl/rx_ba.h; A=mlme/amsdu.h
m $R 'sn != b->sn || ' ''
m $R '|| idx != b->idx + 1' ''
m $R 'b->fill[b->at] = b->bad[b->at] = 0;' 'b->fill[b->at] = 0;'
m $R 'b->fill[b->at] = b->bad[b->at] = 0;' 'b->bad[b->at] = 0;'
m $R 'b->bad[at] ? 0 : b->fill[at]' 'b->fill[at]'
m $R 'off + ((sizeof h + len + 3) & ~3u) > ANX_HOLD_SIZE' 'off > ANX_HOLD_SIZE'
m $R '	if (b->open)
		return;' ''
m $R 'if (nssn >= 0)' 'if (nssn > 0 && 0)'
m $R 'if (b->open) {' 'if (0) {'
m $R 'b->at = ANX_REORDER_DROP;' 'b->at = ANX_REORDER_PASS;'
m $R 'b->sn = sn & 0xfff;' ''
m $R 'window > ANX_HOLD_PLACES ? ANX_HOLD_PLACES : window' 'window'
m $R 'b->holes++;' ''
m $R 'anx_reorder_flush(&b->r);' ''
m $R '!s->ok || ' ''
m $R '|| pn != s->pn || (part' '|| (part'
m $R 'seq != s->seq || ' ''
m $R '!= s->idx + 1' '< s->idx + 1'
m $R 's->ok = part >= 0' 's->ok = 1'
m $R '& 0x1ff' '& 0xf'
m $R '(bar ? 8 : 4)' '4'
m $A 'n - at < 14' '0'
m $A 'l < 8 || ' ''
m $A 'l > ANX_MSDU_MAX || ' ''
m $A ' || l > n - at - 14' ''
m $A '!(da[0] & 1) && memcmp(da, own, 6)' '0'
m $A 'd[6] == 0x88 && d[7] == 0x8e' '0'
m $A '(da[0] & 1) && d[6]' 'd[6]'
m $A 'memcmp(d, anx_llc_snap, 6) || ' ''
m $A 'r < 0 ? 0 : k' 'k'
m $A '(14 + l + 3) & ~3u' '14 + l'
m $A 'sa[2] == 0x45' '1'
m mlme/reorder.h 'anx_reorder_move(r, sn);         /*' '/*'
echo "rx_ba, amsdu: $n mistakes, $missed not caught"; [ $missed = 0 ]
