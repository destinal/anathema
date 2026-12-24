/* What an access point, or anybody who plays one, can put into the frames these parsers read: right ones with a few bytes changed, cut or made up. In buffers of
 * exactly their length, so that the address sanitizer sees every byte too far. ./fuzz_air ROUNDS SEED */
#include "../src/iwl/rx_ba.h"
#include "../src/iwl/rx_frame.h"
#include "../src/iwl/tx_done.h"
#include "../src/mlme/amsdu.h"
#include "../src/mlme/ht.h"
#include "../src/wpa/ccmp_replay.h"
#include <stdio.h>
#include <stdlib.h>
#define CHECK(x) do { if (!(x)) { printf("fuzz_air.c:%d: %s\n", __LINE__, #x); exit(1); } } while (0)

static uint32_t r32(void) { return (uint32_t)rand() << 16 ^ (uint32_t)rand(); }
static uint8_t *exact(const uint8_t *b, uint32_t n)
{
	uint8_t *x = malloc(n + !n);
	memcpy(x, b, n);
	return x;
}
static uint32_t spoil(uint8_t *b, uint32_t n)
{
	for (int k = (int)(r32() % 5); k-- && n;) b[r32() % n] = (uint8_t)(r32() % 3 ? r32() : r32() % 2 ? 0xff : 0);
	return r32() % 4 ? n : r32() % (n + 1);
}

int main(int c, char **v)
{
	uint32_t rounds = c > 1 ? (uint32_t)atoi(v[1]) : 300000, taken = 0, sessions = 0, usable = 0;
	static const uint8_t ies[] = { 0, 4, 'n', 'a', 'm', 'e', 45, 26, 0x2c, 1, 0x17, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
		61, 22, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
		221, 24, 0, 0x50, 0xf2, 2, 1, 1, 0, 0, 3, 0xa4, 0, 0, 0x27, 0xa4, 0, 0, 0x42, 0x43, 0x5e, 0, 0x62, 0x32, 0x2f, 0 };
	static const uint8_t act[3][9] = { { 3, 0, 7, 3, 0x10, 0, 0, 0x30, 0x12 }, { 3, 1, 7, 0, 0, 2, 0x10, 0, 0 }, { 3, 2, 0, 8, 39, 0 } };
	static const uint8_t own[6] = { 2, 0, 0, 0, 0, 1 };
	uint16_t last[ANX_RX_SEQ_COUNTS];

	srand(c > 2 ? (unsigned)atoi(v[2]) : 1);
	memset(last, 0xff, sizeof last);
	for (uint32_t i = 0; i < rounds; i++) {
		uint8_t b[4096], o[16], *x;
		uint32_t n, a1, a2;
		struct anx_ht_peer p;
		struct anx_ba q, back;

		memcpy(b, ies, sizeof ies); n = spoil(b, sizeof ies); x = exact(b, n);
		anx_ht_parse(&p, x, n);
		usable += (uint32_t)anx_ht_usable(&p, 1);
		CHECK(p.ampdu_exp < 4 && p.density < 8 && p.protect < 4 && p.second >= -1 && p.second <= 1);
		for (int k = 0; k < 4; k++) CHECK(p.ac[k].aifsn >= 2 && p.ac[k].aifsn < 16 && p.ac[k].ecw_min <= p.ac[k].ecw_max && p.ac[k].ecw_max < 16);
		free(x);

		memcpy(b, act[i % 3], 9); n = spoil(b, i % 3 == 2 ? 6 : 9); x = exact(b, n);
		int kind = anx_ba_parse(&q, x, n);
		if (kind == ANX_ADDBA_REQ) {
			struct anx_reorder r;
			uint16_t w = anx_ba_window(&q, ANX_BA_WINDOW);
			CHECK(w >= 1 && w <= 64 && q.ssn < 4096 && q.tid < 16);
			anx_reorder_start(&r, q.ssn, w);
			CHECK(r.mask < ANX_HOLD_PLACES && r.mask + 1 >= r.size);
			CHECK(anx_addba_answer(o, &q, (uint16_t)(r32() % 2 ? 0 : 37), w, 1) == ANX_ADDBA_LEN && anx_ba_parse(&back, o, 9) == ANX_ADDBA_RESP);
			CHECK(back.tid == q.tid && back.token == q.token && back.window == w && back.amsdu <= q.amsdu);
			sessions++;
		}
		free(x);

		n = r32() % 12; for (uint32_t k = 0; k < n; k++) b[k] = (uint8_t)(r32() % 3 ? r32() : 0); x = exact(b, n);
		if (iwl_frame_release((int)(i & 1), x, n, &a1, &a2)) CHECK(a1 < 256 && a2 < 4096);
		free(x);
		n = r32() % 80; for (uint32_t k = 0; k < n; k++) b[k] = (uint8_t)(r32() % 3 ? r32() : 0); if (n > 29) { b[28] &= 7; b[29] = 0; } x = exact(b, n);
		for (uint32_t k = 0; iwl_ba_entry(x, n, k, &a1, &a2); k++) CHECK(k < 6);
		free(x);

		/* headers of any kind: how long, which counter, where the padding is */
		n = 26 + r32() % 40; for (uint32_t k = 0; k < n; k++) b[k] = (uint8_t)r32(); x = exact(b, n);
		CHECK(anx_rx_pad_at(x, (int)(r32() % 2)) <= 38);
		int ctr = anx_ccmp_replay_counter(x, n);
		CHECK(ctr >= -1 && ctr < ANX_CCMP_NCTR);
		taken += (uint32_t)anx_rx_duplicate(last, x);
		taken += (uint32_t)anx_amsdu_check(x, n, own);
		free(x);
	}
	CHECK(sessions > rounds / 10 && usable > rounds / 10);  /* enough of it got past the first check */
	printf("fuzz_air: %u rounds ok, %u sessions, %u networks with 802.11n, %u\n", rounds, sessions, usable, taken);
}
