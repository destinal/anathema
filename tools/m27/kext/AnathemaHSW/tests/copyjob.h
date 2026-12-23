// A client's copy by the execution units, for the tests: through page tables, TLBs and level 3 cache as any program's work.
// (A client's own MI_LOAD_REGISTER_MEM does nothing on the real chip, so registers can't carry the data.)
// SPDX-License-Identifier: MIT
#pragma once
#include "../hgt_regs.h"
#include "../hgt_eu.h"
#include "../hgt_kernels.h"
enum { COPY_DW = 80, COPY_KERNEL = 0, SUM_KERNEL = 0x100, COPY_CURBE = 0x280, COPY_FIRST = 0x2c0, COPY_STEP = 0xc0, COPY_PAIRS = 17 };   // COPY_DW: dwords in a batch, at most

// page: 4 KB of zeroed memory that the client has at va. which < COPY_PAIRS: a place in it for one pair of addresses
static inline void copyPair(uint32_t *page, uint32_t which, uint32_t from, uint32_t to, bool sum = false)
{
	uint32_t off = COPY_FIRST + which * COPY_STEP, *t = page + off / 4;
	for (uint32_t i = 0; i < sizeof kCopy / 4; i++) page[COPY_KERNEL / 4 + i] = kCopy[i];
	for (uint32_t i = 0; i < sizeof kSum / 4; i++) page[SUM_KERNEL / 4 + i] = kSum[i];
	t[0] = off + 0x20; t[1] = off + 0x40;
	t[32] = sum ? SUM_KERNEL : COPY_KERNEL; t[35] = off | 2; t[36] = 1 << 16; t[37] = 1;      // the descriptor
	for (int i = 0; i < 2; i++) {
		uint32_t *s = t + 8 + i * 8, size = (1 << 27) - 1;      // 128 MB of raw bytes
		s[0] = 4u << 29 | 0x1ff << 18; s[1] = i ? to : from; s[2] = (size >> 7 & 0x3fff) << 16 | (size & 0x7f); s[3] = size >> 21 << 21;
		s[5] = 1 << 16;                                         // kept in the level 3 cache
		s[7] = 4 << 25 | 5 << 22 | 6 << 19 | 7 << 16;
	}
}
// The same page with groups that only turn: copyGroups(p, va, 0, groups) runs them. More than 140 of them: new ones start all the time
static inline void spinPage(uint32_t *page, uint32_t turns)
{
	copyPair(page, 0, 0x400000, 0x400000);
	for (uint32_t i = 0; i < sizeof kSpin / 4; i++) page[COPY_KERNEL / 4 + i] = kSpin[i];
	page[COPY_CURBE / 4] = turns;
}
// The same page with threads that each start a child and end; the child counts in buffer `count` (shaders/child.asm). offset, handle: see
// shaders/spawn.asm. media: they end as threads of the media pipeline. alone: no parent, the counting program itself is what runs. early: it first says that it is done.
// copyGroups(p, va, 0, groups, 0, 2)
static inline void spawnPage(uint32_t *page, uint32_t count, uint32_t offset, uint32_t handle, bool media, bool alone, bool early = false)
{
	enum { CHILD = 0x100 };
	copyPair(page, 0, count, count);
	for (uint32_t i = 0; i < sizeof kSpawn / 4; i++) page[COPY_KERNEL / 4 + i] = kSpawn[i];
	if (media) page[(COPY_KERNEL + sizeof kSpawn) / 4 - 1] = 0x82000000;
	for (uint32_t i = 0; i < sizeof kChild / 4; i++) page[CHILD / 4 + i] = kChild[i];
	if (early) for (uint32_t i = 0; i < sizeof kEarly / 4; i++) page[CHILD / 4 + i] = kEarly[i];
	else if (alone) page[(CHILD + sizeof kChild) / 4 - 1] = 0x82000010;
	for (int i = 0; i < 2; i++) page[COPY_FIRST / 4 + 8 + i * 8 + 5] = 0;       // around the level 3 cache, so that the CPU sees it at once, also when the engine hangs
	page[COPY_CURBE / 4 + 1] = offset; page[COPY_CURBE / 4 + 2] = handle;
	uint32_t *d = page + (COPY_FIRST + 0x80) / 4;
	for (int i = 0; i < 8; i++) d[8 + i] = d[i];
	d[8] = CHILD;
	if (alone) d[0] = CHILD;
}
// One thread of the media pipeline, whose program may start others (order of the commands: i915's gen7_renderclear.c, MIT). No parser lets it through
static inline uint32_t *mediaThread(uint32_t *p, uint32_t va)
{
	auto put = [&](uint32_t v) { *p++ = v; };
	auto pipe = [&](uint32_t f) { put(PIPE_CONTROL); put(f); put(0); put(0); };
	pipe(PC_RT_FLUSH | PC_DEPTH_FLUSH | PC_DC_FLUSH | PC_CS_STALL); pipe(PC_SCOREBOARD | PC_CS_STALL); pipe(PC_STATE_INV);
	put(PIPELINE_SELECT | 1); put(0);
	put(STATE_BASE_ADDRESS | 8); for (int i = 0; i < 5; i++) put(va | 1); put(0); put(1); put(0); put(1);
	pipe(PC_SCOREBOARD | PC_CS_STALL); pipe(PC_STATE_INV);
	put(MEDIA_VFE_STATE | 6); put(0); put(63 << 16 | 32 << 8); put(0); put(2 << 16 | 2); put(0); put(0); put(0);
	put(MEDIA_CURBE_LOAD | 2); put(0); put(64); put(COPY_CURBE);
	put(MEDIA_INTERFACE_DESCRIPTOR_LOAD | 2); put(0); put(64); put(COPY_FIRST + 0x80);
	put(MEDIA_OBJECT | 7); put(0); put(1u << 31); put(0); put(0); put(0); put(0); put(0); put(0);
	put(MEDIA_STATE_FLUSH); put(0);
	pipe(PC_DC_FLUSH | PC_CS_STALL);
	return p;
}
// Runs groups of a pair. copyPages: copies the first 256 bytes of each of n pages, with what copyPair wrote at va. Returns the end of what it wrote
static inline uint32_t *copyGroups(uint32_t *p, uint32_t va, uint32_t which, uint32_t groups, uint32_t indirect = 0, uint32_t descs = 1)       // indirect: address of the three numbers
{
	auto put = [&](uint32_t v) { *p++ = v; };
	auto pipe = [&](uint32_t f) { put(PIPE_CONTROL); put(f); put(0); put(0); };
	pipe(PC_RT_FLUSH | PC_DEPTH_FLUSH | PC_DC_FLUSH | PC_CS_STALL);
	pipe(PC_SCOREBOARD | PC_CS_STALL); pipe(PC_STATE_INV);
	put(PIPELINE_SELECT | 2); put(0);
	put(STATE_BASE_ADDRESS | 8); for (int i = 0; i < 5; i++) put(va | 1); put(0); put(1); put(0); put(1);
	pipe(PC_SCOREBOARD | PC_CS_STALL); pipe(PC_STATE_INV);
	put(MEDIA_VFE_STATE | 6); put(0); put((EU_THREADS - 1) << 16 | 1 << 7 | 1 << 6 | 1 << 2); put(0); put(2); put(0); put(0); put(0);
	put(MEDIA_CURBE_LOAD | 2); put(0); put(64); put(COPY_CURBE);
	put(MEDIA_INTERFACE_DESCRIPTOR_LOAD | 2); put(0); put(32 * descs); put(COPY_FIRST + which * COPY_STEP + 0x80);
	if (indirect) for (uint32_t i = 0; i < 3; i++) { put(MI(OP_LRM, 1)); put(0x2500 + i * 4); put(indirect + i * 4); }
	put(GPGPU_WALKER | 9 | (indirect ? 1 << 10 : 0)); put(0); put(1 << 30); put(0); put(groups); put(0); put(1); put(0); put(1); put(0xffff); put(0xffffffff);
	put(MEDIA_STATE_FLUSH); put(0);
	pipe(PC_DC_FLUSH | PC_CS_STALL);
	return p;
}
static inline uint32_t *copyPages(uint32_t *p, uint32_t va, uint32_t which, uint32_t n) { return copyGroups(p, va, which, n * 4); }
