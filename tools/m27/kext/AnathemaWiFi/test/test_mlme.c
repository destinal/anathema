/* src/mlme: what an access point says about WMM and 802.11n, what we answer, block ack frames, the reorder window */
#include <stdio.h>
#include <stdlib.h>
#include "mlme/ht.h"
#include "mlme/reorder.h"

static int bad;
#define CHECK(c) do { if (!(c)) { printf("FAIL %s:%d %s\n", __FILE__, __LINE__, #c); bad++; } } while (0)

static const uint8_t beacon[] = { 0, 1, 'x',
	45, 26, 0x6e, 0x01, 0x17, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
	61, 22, 36, 0x05, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
	221, 24, 0x00, 0x50, 0xf2, 0x02, 0x01, 0x01, 0x80, 0, 0x03, 0xa4, 0, 0, 0x27, 0xa4, 0, 0, 0x42, 0x43, 0x5e, 0, 0x62, 0x32, 0x2f, 0 };

static void elements(void)
{
	struct anx_ht_peer p;
	uint8_t b[sizeof beacon], o[64];

	anx_ht_parse(&p, beacon, sizeof beacon);
	CHECK(p.ht && p.wmm && p.edca && p.mcs[0] == 0xff && p.mcs[1] == 0xff && p.sgi20 && p.sgi40 && p.w40);
	CHECK(p.ampdu_exp == 3 && p.density == 5 && p.rx_stbc == 1 && p.primary == 36 && p.second == 1 && p.protect == 1);
	CHECK(p.ac[ANX_AC_BE].aifsn == 3 && p.ac[ANX_AC_BE].ecw_min == 4 && p.ac[ANX_AC_BE].ecw_max == 10);
	CHECK(p.ac[ANX_AC_BK].aifsn == 7 && p.ac[ANX_AC_VI].txop == 94 && p.ac[ANX_AC_VO].txop == 47 && p.ac[ANX_AC_VO].ecw_max == 3);
	CHECK(anx_ht_usable(&p, 1) && !anx_ht_usable(&p, 0));
	for (uint32_t n = 0; n < sizeof beacon; n++) {      /* cut short anywhere: the last element is not there */
		uint8_t *c = malloc(n ? n : 1);
		memcpy(c, beacon, n);
		anx_ht_parse(&p, c, n);
		CHECK(!p.wmm);
		free(c);
	}
	memcpy(b, beacon, sizeof b); b[8] = 0x7f;           /* MCS 7 missing */
	anx_ht_parse(&p, b, sizeof b); CHECK(p.ht && !anx_ht_usable(&p, 1));
	memcpy(b, beacon, sizeof b); b[34] = 0x01;          /* 20 MHz only */
	anx_ht_parse(&p, b, sizeof b); CHECK(p.second == 0);
	memcpy(b, beacon, sizeof b); b[34] = 0x07;
	anx_ht_parse(&p, b, sizeof b); CHECK(p.second == -1);
	memcpy(b, beacon, sizeof b); b[31] = 62;            /* no operation element */
	anx_ht_parse(&p, b, sizeof b); CHECK(!p.ht && !anx_ht_usable(&p, 1));
	memcpy(b, beacon, sizeof b); b[65] = 0x00;          /* AIFSN 0, then CWmin above CWmax: the defaults */
	anx_ht_parse(&p, b, sizeof b); CHECK(p.ac[ANX_AC_BE].aifsn == 3 && p.ac[ANX_AC_BK].aifsn == 7);
	memcpy(b, beacon, sizeof b); b[66] = 0x4a;
	anx_ht_parse(&p, b, sizeof b); CHECK(p.ac[ANX_AC_BE].ecw_min == 4 && p.ac[ANX_AC_BE].ecw_max == 10);
	for (int id = 45; id <= 61; id += 16) {             /* too short, at the very end */
		uint8_t *c = malloc(4);
		c[0] = (uint8_t)id; c[1] = 2; c[2] = c[3] = 0xff;
		anx_ht_parse(&p, c, 4); CHECK(!p.ht && !p.mcs[0] && !p.primary);
		free(c);
	}

	struct anx_ht_own own = { 2, 1, 1, 0, 3, 5, 1 };
	CHECK(anx_ht_put_caps(o, &own) == 28 && o[0] == 45 && o[1] == 26 && o[2] == 0x2c && o[3] == 1 && o[4] == 0x17 && o[5] == 0xff && o[6] == 0xff && !o[7]);
	own.w40 = 1; own.streams = 1;
	anx_ht_put_caps(o, &own); CHECK(o[2] == 0x6e && o[5] == 0xff && !o[6]);
	CHECK(anx_wmm_put_info(o) == 9 && o[0] == 221 && o[1] == 7);
	anx_ht_parse(&p, o, 9); CHECK(p.wmm && !p.edca && p.ac[ANX_AC_VO].aifsn == 2);
}

static void frames(void)
{
	static const uint8_t req[9] = { 3, 0, 0x5a, 0x03, 0x10, 0, 0, 0x30, 0x12 };     /* A-MSDU, immediate, TID 0, window 64, from 0x123 */
	struct anx_ba a;
	uint8_t o[16];

	CHECK(anx_ba_parse(&a, req, 9) == ANX_ADDBA_REQ && a.token == 0x5a && a.amsdu && a.immediate && !a.tid && a.window == 64 && a.ssn == 0x123);
	CHECK(anx_ba_parse(&a, req, 8) == ANX_BA_NONE);
	anx_ba_parse(&a, req, 9);
	CHECK(anx_ba_window(&a, 64) == 64 && anx_ba_window(&a, 32) == 32);
	a.window = 0; CHECK(anx_ba_window(&a, 64) == 64);
	a.window = 8; CHECK(anx_ba_window(&a, 64) == 8);
	a.tid = 5;
	CHECK(anx_addba_answer(o, &a, 0, 64, 1) == 9 && o[5] == 0x17); a.amsdu = 0; CHECK(anx_addba_answer(o, &a, 0, 64, 1) == 9 && o[5] == 0x16); a.amsdu = 1;
	CHECK(anx_addba_answer(o, &a, 0, 64, 0) == 9 && o[2] == 0x5a && !o[3] && !o[4] && o[5] == 0x16 && o[6] == 0x10 && !o[7] && !o[8]);
	CHECK(anx_ba_parse(&a, o, 9) == ANX_ADDBA_RESP && !a.amsdu && a.immediate && a.tid == 5 && a.window == 64 && !a.status);
	anx_addba_answer(o, &a, ANX_BA_DECLINED, 64, 1); anx_ba_parse(&a, o, 9); CHECK(a.status == 37);
	CHECK(anx_delba_put(o, 6, 0, 39) == 6 && anx_ba_parse(&a, o, 6) == ANX_DELBA && a.tid == 6 && !a.initiator && a.status == 39);
	anx_delba_put(o, 6, 1, 1); anx_ba_parse(&a, o, 6); CHECK(a.initiator);
	CHECK(anx_ba_parse(&a, o, 5) == ANX_BA_NONE);
	o[0] = 4; CHECK(anx_ba_parse(&a, o, 6) == ANX_BA_NONE);
}

static struct anx_reorder R;
static int place[ANX_REORDER_MAX], out[100000], nout;
static void drain(uint64_t now) { for (int v; (v = anx_reorder_pop(&R, now)) >= 0;) { CHECK(place[v] >= 0); out[nout++] = place[v]; place[v] = -1; } }
/* N: the frame's count since the start, its number is N & 0xfff */
static int rx(int n, uint64_t now)
{
	int v;
	while ((v = anx_reorder_rx(&R, (uint16_t)(n & 0xfff), now)) == ANX_REORDER_MOVED)
		drain(now);
	if (v == ANX_REORDER_PASS)
		out[nout++] = n;
	else if (v >= 0) {
		CHECK(v <= R.mask && place[v] == -1);
		place[v] = n;
	}
	drain(now);
	return v;
}
static void start(int ssn, int size) { nout = 0; for (int i = 0; i < ANX_REORDER_MAX; i++) place[i] = -1; anx_reorder_start(&R, (uint16_t)(ssn & 0xfff), (uint16_t)size); }

static void window(void)
{
	start(4090, 64);
	rx(4089, 0); CHECK(nout == 1);                              /* on its way before the session began */
	rx(4090, 0); rx(4092, 0); rx(4093, 0); CHECK(nout == 2);
	CHECK(rx(4092, 0) == ANX_REORDER_DROP && rx(4090, 0) == ANX_REORDER_DROP && rx(4089, 0) == ANX_REORDER_DROP);
	rx(4091, 0); CHECK(nout == 5 && out[2] == 4091 && out[4] == 4093 && !R.kept);
	rx(4095, 10); rx(4097, 20);                                 /* 4094 and 4096 (= 0) are missing */
	CHECK(!anx_reorder_tick(&R, 109)); CHECK(anx_reorder_tick(&R, 110)); drain(110);
	CHECK(nout == 6 && out[5] == 4095 && R.head == 0);
	CHECK(!anx_reorder_tick(&R, 209)); CHECK(anx_reorder_tick(&R, 210)); drain(210);
	CHECK(nout == 7 && out[6] == 4097 && R.head == 2 && !anx_reorder_tick(&R, 999));
	rx(4099, 1000); anx_reorder_move(&R, 3); drain(1000); CHECK(nout == 8 && R.head == 4);      /* block ack request */
	anx_reorder_move(&R, 1); drain(1000); CHECK(R.head == 4);                                   /* an old one */
	rx(4096 + 6, 1000); rx(4096 + 5 + 64, 1000); CHECK(nout == 9 && out[8] == 4102 && R.head == 7);  /* past the window */
	rx(4096 + 7, 1000); CHECK(nout == 10);
	anx_reorder_stop(&R); drain(1000); CHECK(nout == 11 && out[10] == 4096 + 69 && !R.kept);
	CHECK(rx(4096 + 3, 1000) == ANX_REORDER_PASS);
	start(0, 1); for (int i = 0; i < 10; i++) rx(i, 0);
	CHECK(nout == 10);
	rx(12, 0); CHECK(nout == 11 && rx(11, 0) == ANX_REORDER_DROP);
}

/* any order inside the window, repeats, frames lost for good: what comes out rises, each once, and only the lost are missing */
static void any(int size, int lost, unsigned seed)
{
	static uint8_t here[40000];
	int N = 20000, base = 0, first = 3000, gone = 0;
	uint64_t now = 0;

	srand(seed); start(first, size); memset(here, 0, sizeof here);
	while (base < N) {
		int n = base + rand() % size;
		now++;
		if (n < N && !here[n]) {
			if (lost && rand() % lost == 0) { here[n] = 2; gone++; }
			else { here[n] = 1; CHECK(rx(first + n, now) != ANX_REORDER_DROP); }
		} else if (n < N && here[n] == 1 && rand() % 4 == 0) {
			int k = nout;
			if (nout) CHECK(rx(first + n, now) == ANX_REORDER_DROP && nout == k);
		}
		int b = base;
		while (base < N && here[base]) base++;
		if (lost && b != base && rand() % 2) { anx_reorder_move(&R, (uint16_t)(first + base)); drain(now); }    /* the sender's request */
	}
	anx_reorder_stop(&R); drain(now);
	CHECK(nout == N - gone);
	for (int i = 1; i < nout; i++) if (out[i] <= out[i - 1]) { CHECK(!"rising"); break; }
}

int main(void)
{
	elements(); frames(); window();
	for (unsigned s = 1; s <= 20; s++) { any(64, 0, s); any(64, 50, s); any(7, 10, s); any(256, 100, s); }
	if (!bad) printf("mlme: ok\n");
	return bad != 0;
}
