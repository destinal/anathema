#!/bin/bash
# each of these mistakes in src/mlme has to be caught by test_mlme.c
cd "$(dirname "$0")/.."; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT; missed=0; n=0
m() { # FILE FROM TO
	mkdir -p "$t/mlme"; cp src/mlme/*.h "$t/mlme/"; python3 -I - "$t/mlme/$1" "$2" "$3" <<'P' || { echo "no such text: $2"; missed=$((missed+1)); return; }
import sys
s = open(sys.argv[1]).read(); assert sys.argv[2] in s; open(sys.argv[1], "w").write(s.replace(sys.argv[2], sys.argv[3], 1))
P
	n=$((n+1)); clang -w -g -fsanitize=address,undefined -I"$t" test/test_mlme.c -o "$t/x" && ! timeout 20 "$t/x" >/dev/null 2>&1 || { echo "MISSED: $1: $2 -> $3"; missed=$((missed+1)); }
}
m reorder.h 'sn - r->size + 1' 'sn - r->size'
m reorder.h 'return ANX_REORDER_DROP;    /* here already */' 'return at;'
m reorder.h 'return r->begun ? ANX_REORDER_DROP : ANX_REORDER_PASS' 'return ANX_REORDER_PASS'
m reorder.h 'return r->begun ? ANX_REORDER_DROP : ANX_REORDER_PASS' 'return ANX_REORDER_DROP'
m reorder.h '(a - b) & 0xfff' '(a - b) & 0x1fff'
m reorder.h 'r->head = r->to = (uint16_t)((sn + 1) & 0xfff)' 'r->head = r->to = sn'
m reorder.h 'now - r->since < ANX_REORDER_HOLE_MS' 'now - r->since <= ANX_REORDER_HOLE_MS'
m reorder.h 'anx_sn_ahead(sn, r->head) < 2048 &&' ''
m reorder.h 'r->have[at / 32] &= ~(1u << (at % 32));' ''
m reorder.h 'if (d >= r->size)' 'if (d > r->size)'
m reorder.h 'r->mask + 1 < r->size' 'r->mask + 1 < r->size && 0'
m reorder.h 'uint16_t at = r->head & r->mask' 'uint16_t at = r->head % r->size'
m ht.h 'l == 26 &&' ''
m ht.h 'l == 22 &&' ''
m ht.h 'i + 2 + ies[i + 1] <= n' '1'
m ht.h '!(e[1] & 4)' '0'
m ht.h '(a[0] & 15) < 2' '0'
m ht.h '(a[1] & 15) > (a[1] >> 4)' '0'
m ht.h 'p->mcs[0] == 0xff' '1'
m ht.h 'o[6] = c->streams > 1 ? 0xff : 0' 'o[6] = 0xff'
m ht.h 'amsdu && req->amsdu' 'req->amsdu'
m ht.h 'amsdu && req->amsdu' 'amsdu'
m ht.h 'req->window && ' ''
m ht.h '>> 4);
	a->amsdu' ');
	a->amsdu'
echo "mlme: $n mistakes, $missed not caught"; [ $missed = 0 ]
