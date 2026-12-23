// SPDX-License-Identifier: MIT
// See hgt_eu.h. The first half (every hardware thread clears its registers, media pipeline) is rewritten from Linux's
// i915 as OpenBSD carries it (openbsd/src f7752989, sys/dev/pci/drm/i915/gt/gen7_renderclear.c, MIT, Copyright (c) 2019
// Intel Corporation; the licence text is in hgt.cpp). The second half (shared local memory, which Linux leaves) is Anathema's;
// the order of its commands follows Mesa's hasvk (src/intel/vulkan_hasvk, MIT, Copyright (c) 2015 Intel Corporation).
#include "hgt_eu.h"
#include "hgt_regs.h"

namespace {
enum : uint32_t {                       // offsets in the buffer
	KERNEL1 = 0x2000, KERNEL2 = 0x2400, DESC = 0x2800, TABLE1 = 0x2880, TABLE2 = 0x28a0, SURF1 = 0x28c0, SURF2 = 0x28e0, CURBE = 0x2980,
	STATE = 0x2000,                     // surface state base: binding tables are named with 16 bits from here
	SLM_GROUPS = 4,                     // each owns all 64 KB of a half slice and stays a while: two of them would do
	STAY = 0x1e00,                      // turns a thread waits so that the next finds another place (i915: GT3_INLINE_DATA_DELAYS)
};
struct Cs {
	uint32_t *p;
	void put(uint32_t v) { *p++ = v; }
	void pipe(uint32_t f) { put(PIPE_CONTROL); put(f); put(0); put(0); }
	void flush() { pipe(PC_RT_FLUSH | PC_DEPTH_FLUSH | PC_DC_FLUSH | PC_CS_STALL); }
	void invalidate() { pipe(PC_SCOREBOARD | PC_CS_STALL); pipe(PC_STATE_INV); }
	void select(uint32_t which) { flush(); invalidate(); put(PIPELINE_SELECT | which); put(0); invalidate(); flush(); }
	void vfe(uint32_t mode, uint32_t curbe) { put(MEDIA_VFE_STATE | 6); put(0); put((EU_THREADS - 1) << 16 | mode); put(0); put(curbe); put(0); put(0); put(0); }
	void descriptors() { put(MEDIA_INTERFACE_DESCRIPTOR_LOAD | 2); put(0); put(64); put(DESC); }
};
} // namespace

uint32_t hgtEUJob(uint32_t *b, uint32_t va, const HgtEU *p)
{
	auto at = [b](uint32_t off) { return b + off / 4; };
	for (uint32_t i = 0; i < p->grfBytes / 4; i++) at(KERNEL1)[i] = p->grf[i];
	for (uint32_t i = 0; i < p->slmBytes / 4; i++) at(KERNEL2)[i] = p->slm[i];
	uint32_t *d = at(DESC);
	d[0] = KERNEL1; d[1] = 1 << 7 | 1 << 13; d[3] = (TABLE1 - STATE) | 1;
	d += 8;
	d[0] = KERNEL2; d[3] = (TABLE2 - STATE) | 1; d[4] = 1 << 16; d[5] = 16 << 16 | 1;     // one register of constants, 64 KB, one thread
	*at(TABLE1) = SURF1 - STATE;
	*at(TABLE2) = SURF2 - STATE;
	uint32_t *s = at(SURF1);                                // 2D, B8G8R8A8, render cache read and write
	s[0] = 1u << 29 | 0xc0 << 18 | 1 << 8; s[1] = va + EU_SURFACE; s[2] = (EU_SURFACE_HEIGHT - 1) << 16 | (EU_SURFACE_WIDTH / 4 - 1); s[3] = EU_SURFACE_WIDTH - 1;
	s[7] = 4 << 25 | 5 << 22 | 6 << 19 | 7 << 16;
	s = at(SURF2);                                          // a buffer of 4096 raw bytes
	s[0] = 4u << 29 | 0x1ff << 18; s[1] = va + EU_MARKS; s[2] = (4095 >> 7) << 16 | (4095 & 0x7f);
	s[7] = 4 << 25 | 5 << 22 | 6 << 19 | 7 << 16;
	uint32_t *c = at(CURBE);
	c[0] = p->slmWord; c[1] = p->mark; c[2] = STAY;

	Cs o{b};
	// shared local memory, as a compute job
	o.select(2);
	o.put(STATE_BASE_ADDRESS | 8);
	o.put(va | 1); o.put((va + STATE) | 1); o.put(va | 1); o.put(va | 1); o.put(va | 1);
	o.put(0); o.put(1); o.put(0); o.put(1);                 // no bounds
	o.invalidate();
	o.vfe(1 << 7 | 1 << 6 | 1 << 2, 2);
	o.put(MEDIA_CURBE_LOAD | 2); o.put(0); o.put(64); o.put(CURBE);
	o.descriptors();
	o.put(GPGPU_WALKER | 9); o.put(1); o.put(1 << 30); o.put(0); o.put(SLM_GROUPS); o.put(0); o.put(1); o.put(0); o.put(1); o.put(0xffff); o.put(0xffffffff);
	o.put(MEDIA_STATE_FLUSH); o.put(0);
	// the registers of every hardware thread; the blocks they write also push others' pixels out of the render cache
	o.select(1);
	o.vfe(1 << 8, 0);
	o.descriptors();
	for (uint32_t i = 0; i < EU_THREADS; i++) {
		o.put(MEDIA_OBJECT | 7);
		for (int k = 0; k < 5; k++) o.put(0);
		o.put((i / 16) * 16 << 16 | (i % 16) * 64); o.put(p->grfWord); o.put(STAY);
		o.put(0);
	}
	o.flush();
	o.put(MI(OP_BATCH_END, 0)); o.put(0);
	return (uint32_t)(o.p - b) * 4;
}
