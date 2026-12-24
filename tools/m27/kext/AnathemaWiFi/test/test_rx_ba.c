/* src/iwl/rx_ba.h and src/mlme/amsdu.h: order, holes, parts of A-MSDUs, and whatever the air may bring */
#include "../src/iwl/rx_ba.h"
#include "../src/mlme/amsdu.h"
#include <stdio.h>
#include <stdlib.h>
#define CHECK(x) do { if (!(x)) { printf("test_rx_ba.c:%d: %s\n", __LINE__, #x); exit(1); } } while (0)

static struct anx_rx_ba B;
static struct { int n, part; uint32_t len; } got[100000];
static int ngot;
static struct anx_rx_parts P;
static uint64_t lastpn;

/* what the driver does behind it: strict packet numbers, parts only behind their first */
static void take(void *ctx, const uint8_t *f, uint32_t len, uint32_t status, int part)
{
	uint32_t n;
	(void)ctx;
	CHECK(len >= 8);
	memcpy(&n, f, 4);
	CHECK(status == (n ^ 0x5555u) && f[len - 1] == (uint8_t)(n + len));
	if (part >= 0 && (part & ANX_PART_INDEX)) {
		CHECK(anx_rx_part_follows(&P, part, (uint16_t)(n & 0xfff), n + 1));
	} else {
		CHECK(n + 1 > lastpn);
		lastpn = n + 1;
		anx_rx_part_first(&P, part, (uint16_t)(n & 0xfff), n + 1);
	}
	got[ngot].n = (int)n; got[ngot].part = part; got[ngot++].len = len;
}

static void put(int n, int part, uint32_t len, int nssn, uint64_t now)
{
	uint8_t *f = malloc(len);
	uint32_t v = (uint32_t)n;
	memset(f, 0, len); memcpy(f, &v, 4); f[len - 1] = (uint8_t)(v + len);
	anx_rx_ba_frame(&B, now, f, len, v ^ 0x5555u, part, (uint16_t)(n & 0xfff), v + 1, nssn < 0 ? -1 : nssn & 0xfff, take, 0);
	free(f);
}
static void start(int ssn) { anx_rx_ba_start(&B, (uint16_t)(ssn & 0xfff), 64); ngot = 0; lastpn = 0; P.ok = 0; }

static void steps(void)
{
	start(4094);
	put(4094, -1, 100, 4095, 0); put(4096, -1, 100, 4095, 0); CHECK(ngot == 1);
	put(4097, 0, 200, -1, 1); put(4097, 1, 300, -1, 1); put(4097, 2 | 0x80, 40, 4095, 1); CHECK(ngot == 1 && B.waited == 2);
	put(4095, 0, 100, 4098, 2); CHECK(ngot == 2);                                           /* the card counts it at its first part */
	put(4095, 1 | 0x80, 100, 4098, 2); CHECK(ngot == 7 && got[2].part == 0x81 && got[3].n == 4096 && got[4].part == 0 && got[6].part == 0x82 && got[6].len == 40);
	put(4095, 0x80, 100, 4098, 2); put(4096, -1, 100, 4098, 2); CHECK(ngot == 7 && B.twice == 2);
	/* parts without their beginning, or with one missing */
	put(4098, 1, 50, -1, 3); CHECK(ngot == 7 && B.orphans == 1);
	put(4098, 0, 50, -1, 3); put(4098, 2 | 0x80, 50, -1, 3); CHECK(ngot == 8 && B.orphans == 2);
	put(4099, -1, 50, -1, 3); CHECK(ngot == 9);
	/* a hole that is never filled */
	put(4101, -1, 50, 4100, 10); anx_rx_ba_tick(&B, 109, take, 0); CHECK(ngot == 9 && B.r.kept == 1);
	anx_rx_ba_tick(&B, 110, take, 0); CHECK(ngot == 10 && !B.r.kept && B.holes == 1);
	/* the firmware's word, or the access point's */
	put(4104, -1, 50, 4102, 200); anx_rx_ba_release(&B, 4104 & 0xfff, 200, take, 0); CHECK(ngot == 11);
	/* a new key: what waits goes first, and the numbers after it are still taken */
	put(4106, -1, 50, 4105, 200); put(4108, -1, 50, 4105, 200); anx_rx_ba_flush(&B, 200, take, 0); CHECK(ngot == 13 && !B.r.kept);
	put(4109, -1, 50, 4110, 200); CHECK(ngot == 14);
	/* too much for one place: none of it */
	put(4111, 0, 4000, -1, 300); put(4111, 1, 4000, -1, 300); put(4111, 2 | 0x80, 4000, 4110, 300);
	put(4110, -1, 50, 4112, 300); CHECK(ngot == 15 && got[14].n == 4110);
	put(4113, -1, 50, 4112, 300); put(4112, -1, 50, 4114, 300); CHECK(ngot == 17);
	/* the last part of 4115 is missing, 4116 was here already and comes again */
	start(4115); put(4116, -1, 50, -1, 0); put(4115, 0, 50, -1, 0); put(4116, -1, 50, -1, 0); CHECK(ngot == 2 && B.twice == 3);
	put(4119, -1, 50, 4120, 0); CHECK(ngot == 3);                                           /* the firmware waits for none of those before */
	uint8_t z[50] = { 0 }; uint32_t v = 4120; memcpy(z, &v, 4); z[49] = (uint8_t)(v + 50);
	anx_rx_ba_frame(&B, 0, z, 50, v ^ 0x5555, 0, 24, 4121, -1, take, 0); v = B.orphans;
	anx_rx_ba_frame(&B, 0, z, 50, 0, 1, 25, 4121, -1, take, 0); anx_rx_ba_frame(&B, 0, z, 50, 0, 1, 24, 4122, -1, take, 0); CHECK(ngot == 4 && B.orphans == v + 2);
	/* one the driver refuses, with all its parts; what waited behind the one before goes on */
	start(8); v = B.orphans; put(9, -1, 50, -1, 0); put(8, 0, 50, -1, 0); anx_rx_ba_refuse(&B, 0, 0, 11, 77, take, 0); CHECK(ngot == 2);
	anx_rx_ba_frame(&B, 0, z, 50, 0, 1, 11, 77, -1, take, 0); anx_rx_ba_frame(&B, 0, z, 50, 0, 2 | 0x80, 11, 77, -1, take, 0); CHECK(ngot == 2 && B.orphans == v && !B.open);
	put(11, -1, 50, -1, 0); CHECK(B.r.kept == 1);
	/* the end: handed on, or thrown away */
	start(4114);
	put(4116, -1, 50, 4114, 400); anx_rx_ba_stop(&B, 400, take, 0); CHECK(ngot == 1 && !B.r.on);
	put(4117, -1, 50, -1, 400); CHECK(ngot == 2);
	start(5); put(7, -1, 50, 5, 0); anx_rx_ba_stop(&B, 0, 0, 0); CHECK(!ngot && !B.r.on);
	anx_rx_ba_tick(&B, 9999, take, 0); CHECK(!ngot);
	start(5); put(5, -1, 50, 6, 0); CHECK(ngot == 1);
}

/* An access point that sends aggregates, loses and repeats frames, and A-MSDUs of up to 5 parts: everything not lost for good arrives once, in order */
static void sender(unsigned seed)
{
	enum { N = 3000 };
	static uint8_t state[N + 64], parts[N + 64];    /* 1 there, 2 given up */
	int base = 1, fw = (int)(rand() % 4), end = N;
	uint64_t now = 0;
	srand(seed);
	memset(state, 0, sizeof state);
	for (int i = 0; i < N + 64; i++) parts[i] = rand() % 3 ? 0 : (uint8_t)(1 + rand() % 5);
	start(1);
	while (base < end) {
		int order[64], k = 0;
		for (int i = base; i < base + 64 && i < end; i++) if (!state[i] && rand() % 8) order[k++] = i;
		if (rand() % 4 == 0) for (int i = 0; i + 1 < k; i += 2) { int t = order[i]; order[i] = order[i + 1]; order[i + 1] = t; }
		for (int i = 0; i < k; i++) {
			int n = order[i], nssn = -1;
			if (rand() % 20 == 0) continue;
			state[n] = 1;
			if (fw) { nssn = base; while (nssn < end && state[nssn]) nssn++; }
			if (!parts[n]) put(n, -1, 20 + (uint32_t)rand() % 1500, nssn, now);
			else for (int j = 0; j < parts[n]; j++) put(n, j | (j == parts[n] - 1 ? 0x80 : 0), 20 + (uint32_t)rand() % 700, nssn, now);
			if (rand() % 50 == 0) { int c = ngot; put(n, parts[n] ? 0x80 : -1, 30, nssn, now); CHECK(ngot == c); }
		}
		now += 2;
		if (rand() % 6 == 0 && base < end && !state[base]) {    /* given up */
			state[base] = 2;
			if (rand() % 2) { int s = base; while (s < end && state[s]) s++; anx_rx_ba_release(&B, (uint16_t)(s & 0xfff), now, take, 0); }
			else {                  /* the time limit gives up on all that is missing before the first one here */
				for (int i = base; i < end && i < base + 64 && state[i] != 1; i++) state[i] = 2;
				now += 200; anx_rx_ba_tick(&B, now, take, 0); }
		}
		while (base < end && state[base]) base++;
	}
	for (int i = 0; i < 70; i++) { now += 200; anx_rx_ba_tick(&B, now, take, 0); }
	CHECK(!B.r.kept);
	int at = 0;
	for (int n = 1; n < end; n++) {
		if (state[n] != 1) continue;
		for (int j = 0; j < (parts[n] ? parts[n] : 1); j++, at++) CHECK(at < ngot && got[at].n == n);
	}
	CHECK(at == ngot);
}

static void nothing(void *ctx, const uint8_t *f, uint32_t len, uint32_t status, int part)
{
	(void)status; (void)part; CHECK(len <= 4096); for (uint32_t i = 0; i < len; i++) *(uint32_t *)ctx += f[i];
}

static void junk(void)
{
	uint32_t sum = 0;
	for (int i = 0; i < 60000; i++) {
		uint32_t len = rand() % 5 ? (uint32_t)rand() % 60 : (uint32_t)rand() % 4097;
		uint8_t *f = calloc(1, len + 1);
		switch (rand() % 40) {
		case 0: anx_rx_ba_start(&B, (uint16_t)rand(), (uint16_t)(rand() % 1025)); break;
		case 1: anx_rx_ba_stop(&B, (uint64_t)i, rand() % 2 ? nothing : 0, &sum); break;
		case 2: anx_rx_ba_release(&B, (uint16_t)rand(), (uint64_t)i, nothing, &sum); break;
		case 3: anx_rx_ba_tick(&B, (uint64_t)i, nothing, &sum); break;
		case 5: anx_rx_ba_refuse(&B, (uint64_t)i, rand() % 256, (uint16_t)rand(), 0, nothing, &sum); break;
		case 4: anx_rx_ba_flush(&B, (uint64_t)i, nothing, &sum); break;
		default: anx_rx_ba_frame(&B, (uint64_t)i, f, len, 0, rand() % 2 ? -1 : rand() % 256, rand() % 3 ? (uint16_t)(B.r.head + rand() % 80) : (uint16_t)rand(),
			    (uint64_t)(rand() % 3), rand() % 2 ? -1 : rand() % 4096, nothing, &sum);
		}
		CHECK(B.r.kept <= 64);
		free(f);
	}
}

static const uint8_t own[6] = { 0x52, 0x54, 0, 0x12, 0x34, 0x57 };
static uint32_t sub(uint8_t *o, const uint8_t *da, uint32_t len, uint16_t type, int pad)
{
	memcpy(o, da, 6); memset(o + 6, 2, 6); o[12] = (uint8_t)(len >> 8); o[13] = (uint8_t)len;
	memset(o + 14, 7, len); memcpy(o + 14, anx_llc_snap, 6); o[20] = (uint8_t)(type >> 8); o[21] = (uint8_t)type;
	return pad ? (14 + len + 3) & ~3u : 14 + len;
}

static void amsdu(void)
{
	static const uint8_t all[6] = { 255, 255, 255, 255, 255, 255 }, other[6] = { 0x52, 0x54, 0, 0x12, 0x34, 0x58 };
	uint8_t b[8192] = { 0 };
	const uint8_t *d;
	uint32_t n, l, at = 0;

	n = sub(b, own, 61, 0x0800, 1); n += sub(b + n, all, 9, 0x0806, 1); n += sub(b + n, own, 1508, 0x86dd, 0);
	CHECK(anx_amsdu_check(b, n, own) == 3);
	CHECK(anx_amsdu_next(b, n, at, &d, &l, &at) == 1 && l == 61 && d == b + 14 && at == 76);
	CHECK(anx_amsdu_next(b, n, at, &d, &l, &at) == 1 && l == 9 && d == b + 90 && at == 100);
	CHECK(anx_amsdu_next(b, n, at, &d, &l, &at) == 1 && l == 1508 && !anx_amsdu_next(b, n, at, &d, &l, &at));
	CHECK(!anx_amsdu_check(b, n - 1, own) && !anx_amsdu_check(b, 0, own) && !anx_amsdu_check(b, 13, own));
	CHECK(!anx_amsdu_check(b, 80, own));                                    /* cut in the second one's header */
	b[12] = 0xff; CHECK(!anx_amsdu_check(b, n, own)); b[12] = 0;             /* huge */
	b[13] = 7; CHECK(!anx_amsdu_check(b, n, own)); b[13] = 61;               /* no room for the LLC header */
	n = sub(b, own, 2304, 0x0800, 0); CHECK(anx_amsdu_check(b, n, own) == 1); n = sub(b, own, 2305, 0x0800, 0); CHECK(!anx_amsdu_check(b, n, own));
	n = sub(b, other, 60, 0x0800, 1); CHECK(!anx_amsdu_check(b, n, own));
	n = sub(b, own, 60, 0x888e, 1); CHECK(anx_amsdu_check(b, n, own) == 1);  /* access points do that when they change a key */
	n = sub(b, all, 60, 0x888e, 1); CHECK(!anx_amsdu_check(b, n, own));
	n = sub(b, own, 60, 0x0800, 1); b[16] = 4; CHECK(!anx_amsdu_check(b, n, own));
	/* somebody's ordinary IPv4 packet with the A-MSDU bit put on it: "SA" 08 00 45 00 .., "length" = the IP header's id, 60; then a subframe for us */
	uint8_t ip[] = { 0xaa, 0xaa, 3, 0, 0, 0, 8, 0, 0x45, 0, 0, 200, 0, 60 };
	memcpy(b, ip, 14); memcpy(b + 14, anx_llc_snap, 6); n = 76 + sub(b + 76, own, 60, 0x0800, 0);
	CHECK(!anx_amsdu_check(b, n, own) && !anx_amsdu_check(b, n, anx_llc_snap));
	CHECK(anx_amsdu_forged_sa(b + 6));
	static const uint8_t v6[6] = { 0x86, 0xdd, 0x60, 1, 2, 3 }, arp[6] = { 8, 6, 0, 1, 8, 0 }, sony[6] = { 8, 0, 0x46, 1, 2, 3 }, rnd[6] = { 0x86, 0xdd, 0x50, 0, 0, 1 };
	CHECK(anx_amsdu_forged_sa(v6) && anx_amsdu_forged_sa(arp) && !anx_amsdu_forged_sa(sony) && !anx_amsdu_forged_sa(rnd) && !anx_amsdu_forged_sa(own));
	/* whatever comes: never past the end */
	for (int i = 0; i < 60000; i++) {
		uint32_t k = 0, want = (uint32_t)rand() % 5;
		for (uint32_t j = 0; j < want; j++) k += sub(b + k, rand() % 9 ? own : all, 8 + (uint32_t)rand() % (rand() % 9 ? 60 : 1500), 0x0800, 1);
		for (int j = rand() % 4; j && k; j--) b[(uint32_t)rand() % (rand() % 2 ? k : 14)] = (uint8_t)rand();
		if (k && rand() % 3 == 0) k -= (uint32_t)rand() % (k < 40 ? k : 40);
		uint8_t *x = malloc(k + !k);
		memcpy(x, b, k);
		int c = anx_amsdu_check(x, k, own), m = 0;
		uint32_t s = 0;
		at = 0;
		while (c && anx_amsdu_next(x, k, at, &d, &l, &at) > 0) { m++; for (uint32_t j = 0; j < l; j++) s += d[j]; CHECK(l >= 8 && d + l <= x + k); }
		CHECK(m == c && s + 1);
		free(x);
	}
}

int main(void)
{
	uint8_t n[8] = { 0, 0, 0, 0, 0x34, 0xf2, 0x56, 0x3 };
	uint32_t baid, nssn;

	B.hold = malloc(ANX_HOLD_PLACES * ANX_HOLD_SIZE);
	steps();
	for (unsigned i = 0; i < 40; i++) sender(i);
	/* parts: never without the one before, nor behind a frame that was dropped */
	struct anx_rx_parts p = { 0 };
	CHECK(!anx_rx_part_follows(&p, 1, 0, 0));
	anx_rx_part_first(&p, 0, 9, 7); CHECK(anx_rx_part_follows(&p, 1, 9, 7) && anx_rx_part_follows(&p, 0x82, 9, 7) && !anx_rx_part_follows(&p, 2, 9, 7) && !anx_rx_part_follows(&p, 3, 9, 7));
	anx_rx_part_first(&p, 0, 9, 7); CHECK(!anx_rx_part_follows(&p, 2, 9, 7));
	anx_rx_part_first(&p, 0, 9, 7); CHECK(!anx_rx_part_follows(&p, 1, 9, 8));
	anx_rx_part_first(&p, 0, 9, 7); CHECK(!anx_rx_part_follows(&p, 1, 8, 7));
	anx_rx_part_first(&p, -1, 9, 7); CHECK(!anx_rx_part_follows(&p, 1, 9, 7));
	CHECK(iwl_frame_release(1, n, 8, &baid, &nssn) && baid == 3 && nssn == 0x234 && !iwl_frame_release(1, n, 7, &baid, &nssn));
	n[0] = 1; CHECK(!iwl_frame_release(1, n, 8, &baid, &nssn)); n[0] = 0x10; CHECK(!iwl_frame_release(1, n, 8, &baid, &nssn));
	n[0] = 5; n[2] = 0x34; n[3] = 0x12; CHECK(iwl_frame_release(0, n, 4, &baid, &nssn) && baid == 5 && nssn == 0x234 && !iwl_frame_release(0, n, 3, &baid, &nssn));
	junk();
	amsdu();
	free(B.hold);
	puts("rx_ba, amsdu: ok");
}
