// SPDX-License-Identifier: MIT
// astc.cpp: a decoder for ASTC's LDR profile, written from the Khronos Data Format Specification 1.3, chapter 23 (the
// section numbers below are that chapter's). Only what 2D LDR textures need; HDR endpoints decode to the error colour.
#include "astc.h"
#include <algorithm>
#include <cstring>

namespace {

struct Bits {
	uint64_t lo, hi;
	// n <= 16 bits from bit `pos` on; bits past the block read as 0
	uint32_t get(int pos, int n) const
	{
		if (pos >= 128 || n <= 0) return 0;
		uint64_t v = pos >= 64 ? hi >> (pos - 64) : pos ? lo >> pos | hi << (64 - pos) : lo;
		return (uint32_t)(v & ((1u << n) - 1));
	}
};

uint64_t reversed(uint64_t v)
{
	uint64_t r = 0;
	for (int i = 0; i < 64; i++) r |= (v >> i & 1) << (63 - i);
	return r;
}

// a range of 23.12: 2^bits, 3 * 2^bits or 5 * 2^bits values
struct Range {
	uint8_t trits, quints, bits;
	int length(int count) const { return count * bits + (count * 8 * trits + 4) / 5 + (count * 7 * quints + 2) / 3; }
};

// the ranges colours may have, the largest first (23.22)
const Range kColor[] = {{0, 0, 8}, {1, 0, 6}, {0, 1, 5}, {0, 0, 7}, {1, 0, 5}, {0, 1, 4}, {0, 0, 6}, {1, 0, 4}, {0, 1, 3},
                        {0, 0, 5}, {1, 0, 3}, {0, 1, 2}, {0, 0, 4}, {1, 0, 2}, {0, 1, 1}, {0, 0, 3}, {1, 0, 1}};
const int kColors = sizeof kColor / sizeof *kColor;
// weights: table 146, by P * 8 + rho (rho 0 and 1 are not used)
const Range kWeight[16] = {{0, 0, 0}, {0, 0, 0}, {0, 0, 1}, {1, 0, 0}, {0, 0, 2}, {0, 1, 0}, {1, 0, 1}, {0, 0, 3},
                           {0, 0, 0}, {0, 0, 0}, {0, 1, 1}, {1, 0, 2}, {0, 0, 4}, {0, 1, 2}, {1, 0, 3}, {0, 0, 5}};

// "b000b0bb0" of tables 158 and 168: the letters are bits of the value ('a' its lowest), the first one the highest
int pattern(const char *p, int m)
{
	int v = 0;
	for (; *p; p++) v = v << 1 | (*p == '0' ? 0 : m >> (*p - 'a') & 1);
	return v;
}

int replicate(int v, int from, int to)
{
	int r = 0;
	for (int have = 0; have < to; have += from) r |= to - have >= from ? v << (to - have - from) : v >> (from - (to - have));
	return r;
}

struct Tables {
	uint8_t color[sizeof kColor / sizeof *kColor][256];
	uint8_t weight[16][32];
	uint8_t trit[256][5], quint[128][3];
	Tables()
	{
		static const struct { const char *b; int c; } T[7] = {{}, {"000000000", 204}, {"b000b0bb0", 93}, {"cb000cbcb", 44}, {"dcb000dcb", 22}, {"edcb000ed", 11}, {"fedcb000f", 5}},
			Q[6] = {{}, {"000000000", 113}, {"b0000bb00", 54}, {"cb0000cbc", 26}, {"dcb0000dc", 13}, {"edcb0000e", 6}},
			WT[4] = {{}, {"0000000", 50}, {"b000b0b", 23}, {"cb000cb", 11}}, WQ[3] = {{}, {"0000000", 28}, {"b0000b0", 13}};
		memset(color, 0, sizeof color);
		memset(weight, 0, sizeof weight);
		for (int r = 0; r < kColors; r++) { // 23.13
			const Range &k = kColor[r];
			for (int v = 0; v < (k.trits ? 3 : k.quints ? 5 : 1) << k.bits; v++) {
				if (!k.trits && !k.quints) { color[r][v] = (uint8_t)replicate(v, k.bits, 8); continue; }
				const auto &t = (k.trits ? T : Q)[k.bits];
				int m = v & ((1 << k.bits) - 1), A = m & 1 ? 0x1ff : 0;
				int u = ((v >> k.bits) * t.c + pattern(t.b, m)) ^ A;
				color[r][v] = (uint8_t)((A & 0x80) | u >> 2);
			}
		}
		for (int r = 0; r < 16; r++) { // 23.17
			const Range &k = kWeight[r];
			for (int v = 0; v < (k.trits ? 3 : k.quints ? 5 : 1) << k.bits; v++) {
				int u;
				if (!k.trits && !k.quints) u = k.bits ? replicate(v, k.bits, 6) : 0;
				else if (!k.bits) u = k.trits ? (const int[]){0, 32, 63}[v] : (const int[]){0, 16, 32, 47, 63}[v];
				else {
					const auto &t = (k.trits ? WT : WQ)[k.bits];
					int m = v & ((1 << k.bits) - 1), A = m & 1 ? 0x7f : 0;
					u = ((v >> k.bits) * t.c + pattern(t.b, m)) ^ A;
					u = (A & 0x20) | u >> 2;
				}
				weight[r][v] = (uint8_t)(u > 32 ? u + 1 : u);
			}
		}
		for (int i = 0; i < 256; i++) { // five trits of 8 bits (23.12)
			uint8_t *t = trit[i];
			int C;
			if ((i >> 2 & 7) == 7) C = (i >> 5 & 7) << 2 | (i & 3), t[4] = t[3] = 2;
			else {
				C = i & 31;
				if ((i >> 5 & 3) == 3) t[4] = 2, t[3] = i >> 7 & 1;
				else t[4] = i >> 7 & 1, t[3] = i >> 5 & 3;
			}
			int c0 = C & 1, c1 = C >> 1 & 1, c2 = C >> 2 & 1, c3 = C >> 3 & 1, c4 = C >> 4 & 1;
			if ((C & 3) == 3) t[2] = 2, t[1] = c4, t[0] = c3 << 1 | (c2 & ~c3 & 1);
			else if ((C >> 2 & 3) == 3) t[2] = 2, t[1] = 2, t[0] = C & 3;
			else t[2] = c4, t[1] = C >> 2 & 3, t[0] = c1 << 1 | (c0 & ~c1 & 1);
		}
		for (int i = 0; i < 128; i++) { // three quints of 7 bits
			uint8_t *q = quint[i];
			int q0 = i & 1, q3 = i >> 3 & 1, q4 = i >> 4 & 1;
			if ((i >> 1 & 3) == 3 && (i >> 5 & 3) == 0) { q[2] = q0 << 2 | (q4 & ~q0 & 1) << 1 | (q3 & ~q0 & 1); q[1] = q[0] = 4; continue; }
			int C;
			if ((i >> 1 & 3) == 3) q[2] = 4, C = (i >> 3 & 3) << 3 | (~(i >> 5) & 3) << 1 | q0;
			else q[2] = i >> 5 & 3, C = i & 31;
			if ((C & 7) == 5) q[1] = 4, q[0] = C >> 3 & 3;
			else q[1] = C >> 3 & 3, q[0] = C & 7;
		}
	}
};
const Tables &tables()
{
	static const Tables t;
	return t;
}

// `count` values of range r from bit `pos` on (23.12); value = trit or quint above the plain bits
void sequence(const Tables &t, Bits b, int pos, const Range &r, int count, uint8_t *out)
{
	const int end = pos + r.length(count);
	auto take = [&](int n) { // bits past the sequence's end are 0, whatever is stored there
		int have = std::max(0, std::min(n, end - pos));
		uint32_t v = b.get(pos, have);
		pos += n;
		return (int)v;
	};
	const int n = r.bits;
	if (r.trits) {
		static const uint8_t parts[5] = {2, 2, 1, 2, 1};
		for (int i = 0; i < count; i += 5) {
			int m[5], T = 0, at = 0;
			for (int k = 0; k < 5; k++) m[k] = take(n), T |= take(parts[k]) << at, at += parts[k];
			for (int k = 0; k < 5 && i + k < count; k++) out[i + k] = (uint8_t)(t.trit[T][k] << n | m[k]);
		}
	} else if (r.quints) {
		static const uint8_t parts[3] = {3, 2, 2};
		for (int i = 0; i < count; i += 3) {
			int m[3], Q = 0, at = 0;
			for (int k = 0; k < 3; k++) m[k] = take(n), Q |= take(parts[k]) << at, at += parts[k];
			for (int k = 0; k < 3 && i + k < count; k++) out[i + k] = (uint8_t)(t.quint[Q][k] << n | m[k]);
		}
	} else
		for (int i = 0; i < count; i++) out[i] = (uint8_t)take(n);
}

struct Mode {
	int w, h, range;
	bool dual;
};
bool blockMode(int m, Mode &o) // 23.10, table 147
{
	int f87 = m >> 7 & 3, f65 = m >> 5 & 3, rho0 = m >> 4 & 1, rho;
	bool dp = m >> 10 & 1, p = m >> 9 & 1;
	if (m & 3) {
		rho = (m & 3) << 1 | rho0;
		switch (m >> 2 & 3) {
		case 0: o.w = f87 + 4, o.h = f65 + 2; break;
		case 1: o.w = f87 + 8, o.h = f65 + 2; break;
		case 2: o.w = f65 + 2, o.h = f87 + 8; break;
		default:
			if (f87 & 2) o.w = (f87 & 1) + 2, o.h = f65 + 2;
			else o.w = f65 + 2, o.h = (f87 & 1) + 6;
		}
	} else {
		if (!(m >> 2 & 3)) return false;
		rho = (m >> 2 & 3) << 1 | rho0;
		switch (f87) {
		case 0: o.w = 12, o.h = f65 + 2; break;
		case 1: o.w = f65 + 2, o.h = 12; break;
		case 2: o.w = f65 + 6, o.h = (m >> 9 & 3) + 6, dp = p = false; break;
		default:
			if (f65 == 0) o.w = 6, o.h = 10;
			else if (f65 == 1) o.w = 10, o.h = 6;
			else return false;
		}
	}
	o.range = p * 8 + rho;
	o.dual = dp;
	return true;
}

uint32_t hash52(uint32_t p) // 23.21
{
	p ^= p >> 15; p -= p << 17; p += p << 7; p += p << 4; p ^= p >> 5;
	p += p << 16; p ^= p >> 7; p ^= p >> 3; p ^= p << 6; p ^= p >> 17;
	return p;
}
// the twelve seeds of a partition pattern do not depend on the texel, so they are made once a block
struct Pattern {
	uint32_t rnum;
	int s[8], count, shift;
	Pattern(int seed, int n, bool small) : count(n), shift(small)
	{
		seed += (n - 1) * 1024;
		rnum = hash52((uint32_t)seed);
		int a, b;
		if (seed & 1) a = seed & 2 ? 4 : 5, b = n == 3 ? 6 : 5;
		else a = n == 3 ? 6 : 5, b = seed & 2 ? 4 : 5;
		for (int i = 0; i < 8; i++) {
			int v = rnum >> (4 * i) & 15;
			s[i] = v * v >> (i & 1 ? b : a);
		}
		// seeds 9 to 12 only matter for z, which is always 0 here
	}
	int at(int x, int y) const
	{
		x <<= shift, y <<= shift;
		int a = (s[0] * x + s[1] * y + (rnum >> 14)) & 63, b = (s[2] * x + s[3] * y + (rnum >> 10)) & 63;
		int c = count < 3 ? 0 : (s[4] * x + s[5] * y + (rnum >> 6)) & 63, d = count < 4 ? 0 : (s[6] * x + s[7] * y + (rnum >> 2)) & 63;
		return a >= b && a >= c && a >= d ? 0 : b >= c && b >= d ? 1 : c >= d ? 2 : 3;
	}
};

struct Ends {
	int e[2][4];
	bool error;
};
void transfer(int &a, int &b) // bit_transfer_signed
{
	b = b >> 1 | (a & 0x80);
	a = a >> 1 & 0x3f;
	if (a & 0x20) a -= 0x40;
}
void set(int *c, int r, int g, int b, int a, bool contract = false)
{
	if (contract) r = (r + b) >> 1, g = (g + b) >> 1; // blue_contract
	const int v[4] = {r, g, b, a};
	for (int i = 0; i < 4; i++) c[i] = std::min(255, std::max(0, v[i]));
}
void endpoints(int cem, const uint8_t *in, Ends &o) // 23.14
{
	int v[8];
	for (int i = 0; i < 2 * (cem / 4 + 1); i++) v[i] = in[i];
	int *p = o.e[0], *q = o.e[1];
	o.error = false;
	switch (cem) {
	case 0: set(p, v[0], v[0], v[0], 255), set(q, v[1], v[1], v[1], 255); break;
	case 1: {
		int a = v[0] >> 2 | (v[1] & 0xc0), b = a + (v[1] & 0x3f);
		set(p, a, a, a, 255), set(q, b, b, b, 255);
		break;
	}
	case 4: set(p, v[0], v[0], v[0], v[2]), set(q, v[1], v[1], v[1], v[3]); break;
	case 5:
		transfer(v[1], v[0]), transfer(v[3], v[2]);
		set(p, v[0], v[0], v[0], v[2]), set(q, v[0] + v[1], v[0] + v[1], v[0] + v[1], v[2] + v[3]);
		break;
	case 6: case 10:
		set(p, v[0] * v[3] >> 8, v[1] * v[3] >> 8, v[2] * v[3] >> 8, cem == 10 ? v[4] : 255), set(q, v[0], v[1], v[2], cem == 10 ? v[5] : 255);
		break;
	case 8: case 12: {
		int a0 = cem == 12 ? v[6] : 255, a1 = cem == 12 ? v[7] : 255;
		if (v[1] + v[3] + v[5] >= v[0] + v[2] + v[4]) set(p, v[0], v[2], v[4], a0), set(q, v[1], v[3], v[5], a1);
		else set(p, v[1], v[3], v[5], a1, true), set(q, v[0], v[2], v[4], a0, true);
		break;
	}
	case 9: case 13: {
		transfer(v[1], v[0]), transfer(v[3], v[2]), transfer(v[5], v[4]);
		int a0 = 255, a1 = 255;
		if (cem == 13) transfer(v[7], v[6]), a0 = v[6], a1 = v[6] + v[7];
		if (v[1] + v[3] + v[5] >= 0) set(p, v[0], v[2], v[4], a0), set(q, v[0] + v[1], v[2] + v[3], v[4] + v[5], a1);
		else set(p, v[0] + v[1], v[2] + v[3], v[4] + v[5], a1, true), set(q, v[0], v[2], v[4], a0, true);
		break;
	}
	default: o.error = true; // HDR
	}
}

const uint8_t kError[4] = {255, 0, 255, 255};
bool fill(uint8_t *out, int n, const uint8_t *c)
{
	for (int i = 0; i < n; i++) memcpy(out + 4 * i, c, 4);
	return true;
}
// 16 bits to the 8 the texture stores. The specification leaves some room here (23.19), so this is what an M5 does
// (tests/astccheck.mm): linear formats keep 12 bits, C >> 4 out of 4095, and the 8-bit value is the nearest to that; sRGB
// formats keep the top 8 bits, for alpha too
uint8_t to8(uint32_t c, bool srgb) { return (uint8_t)(srgb ? c >> 8 : ((c >> 4) * 255 + 2047) / 4095); }

bool decode(const Bits b, int bw, int bh, bool srgb, uint8_t *out)
{
	const Tables &t = tables();
	const int m = (int)b.get(0, 11), texels = bw * bh;
	if ((m & 0x1ff) == 0x1fc) { // void extent (23.23)
		if (b.get(9, 1) || b.get(10, 2) != 3) return false;
		int c[4] = {(int)b.get(12, 13), (int)b.get(25, 13), (int)b.get(38, 13), (int)b.get(51, 13)};
		bool none = (c[0] & c[1] & c[2] & c[3]) == 0x1fff;
		if (!none && (c[0] >= c[1] || c[2] >= c[3])) return false;
		uint8_t v[4];
		for (int i = 0; i < 4; i++) v[i] = to8((uint32_t)(b.hi >> (16 * i) & 0xffff), srgb);
		return fill(out, texels, v);
	}
	Mode k;
	if (!blockMode(m, k) || k.w > bw || k.h > bh) return false;
	const int parts = (int)b.get(11, 2) + 1, weights = k.w * k.h * (k.dual + 1);
	const Range &wr = kWeight[k.range];
	const int wbits = wr.length(weights);
	if (weights > 64 || wbits < 24 || wbits > 96 || (k.dual && parts == 4)) return false;
	// the colour endpoint modes (23.11): `below` is the first bit under the weights and what lies beneath them
	int cem[4], below = 128 - wbits, start = 17;
	if (parts == 1) cem[0] = (int)b.get(13, 4);
	else {
		start = 29;
		int kind = (int)b.get(23, 2), bits = (int)b.get(25, 4);
		if (!kind) for (int i = 0; i < parts; i++) cem[i] = bits;
		else {
			below -= 3 * parts - 4;
			bits |= (int)b.get(below, 3 * parts - 4) << 4;
			for (int i = 0; i < parts; i++) cem[i] = (kind - 1 + (bits >> i & 1)) << 2 | (bits >> (parts + 2 * i) & 3);
		}
	}
	int second = -1;
	if (k.dual) below -= 2, second = (int)b.get(below, 2);
	int values = 0;
	for (int i = 0; i < parts; i++) values += 2 * (cem[i] / 4 + 1);
	const int room = below - start;
	if (values > 18 || room < (13 * values + 4) / 5) return false;
	int r = 0;
	while (r < kColors - 1 && kColor[r].length(values) > room) r++;
	uint8_t raw[20];
	sequence(t, b, start, kColor[r], values, raw);
	for (int i = 0; i < values; i++) raw[i] = t.color[r][raw[i]];
	Ends e[4];
	for (int i = 0, at = 0; i < parts; at += 2 * (cem[i] / 4 + 1), i++) endpoints(cem[i], raw + at, e[i]);

	uint8_t w[2][64 + 14] = {}, ws[64]; // (what lies past the grid's end is only read with weight 0)
	sequence(t, Bits{reversed(b.hi), reversed(b.lo)}, 0, wr, weights, ws);
	for (int i = 0; i < weights; i++) w[k.dual ? i & 1 : 0][k.dual ? i >> 1 : i] = t.weight[k.range][ws[i]];

	const Pattern pat((int)b.get(13, 10), parts, texels < 31);
	const int ds = (1024 + bw / 2) / (bw - 1), dt = (1024 + bh / 2) / (bh - 1);
	for (int y = 0; y < bh; y++)
		for (int x = 0; x < bw; x++, out += 4) {
			const Ends &p = e[parts > 1 ? pat.at(x, y) : 0];
			if (p.error) { memcpy(out, kError, 4); continue; }
			// 23.18
			const int gs = (ds * x * (k.w - 1) + 32) >> 6, gt = (dt * y * (k.h - 1) + 32) >> 6;
			const int fs = gs & 15, ft = gt & 15, v0 = (gs >> 4) + (gt >> 4) * k.w;
			const int w11 = (fs * ft + 8) >> 4, w10 = ft - w11, w01 = fs - w11, w00 = 16 - fs - ft + w11;
			int i[2] = {0, 0};
			for (int pl = 0; pl <= k.dual; pl++)
				i[pl] = (w[pl][v0] * w00 + w[pl][v0 + 1] * w01 + w[pl][v0 + k.w] * w10 + w[pl][v0 + k.w + 1] * w11 + 8) >> 4;
			for (int c = 0; c < 4; c++) { // 23.19, 23.20
				const int f = i[c == second], c0 = p.e[0][c] << 8 | (srgb ? 0x80 : p.e[0][c]), c1 = p.e[1][c] << 8 | (srgb ? 0x80 : p.e[1][c]);
				out[c] = to8((uint32_t)(c0 * (64 - f) + c1 * f + 32) >> 6, srgb);
			}
		}
	return true;
}

} // namespace

void anaAstcBlock(const uint8_t *block, int bw, int bh, bool srgb, uint8_t *out)
{
	Bits b;
	memcpy(&b, block, 16); // little-endian, like every machine this runs on
	if (!decode(b, bw, bh, srgb, out)) fill(out, bw * bh, kError);
}

void anaAstcImage(const uint8_t *src, size_t srcRow, size_t w, size_t h, int bw, int bh, bool srgb, uint8_t *dst, size_t dstRow)
{
	uint8_t px[12 * 12 * 4], last[16];
	bool have = false;
	for (size_t y = 0; y < h; y += bh, src += srcRow)
		for (size_t x = 0; x < w; x += bw) {
			const uint8_t *b = src + x / bw * 16;
			if (!have || memcmp(b, last, 16)) { // runs of equal blocks (empty parts of atlases) are common
				anaAstcBlock(b, bw, bh, srgb, px);
				memcpy(last, b, 16);
				have = true;
			}
			const size_t n = std::min<size_t>(bw, w - x) * 4;
			for (size_t i = 0; i < (size_t)bh && y + i < h; i++) memcpy(dst + (y + i) * dstRow + x * 4, px + i * bw * 4, n);
		}
}
