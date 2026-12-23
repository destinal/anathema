/* What AnathemaHSW's batch parser lets through, as hasvk was told (haswell VULKAN.md 3): a stand-in for it on Linux, so that a
 * batch that macOS would refuse is found here. Commands by their opcodes from Mesa's genxml (gen75.xml). SPDX-License-Identifier: MIT */
#pragma once
#include <stdint.h>
#include <stdio.h>
#include <stdbool.h>
#include <string.h>

static bool cbIn(uint32_t r, uint32_t a, uint32_t b) { return r >= a && r <= b && !(r & 3); }
static bool cbLoad(uint32_t r)
{
	return cbIn(r, 0x2400, 0x240c) || cbIn(r, 0x2430, 0x2440) || cbIn(r, 0x2500, 0x2508) || cbIn(r, 0x2600, 0x267c) || cbIn(r, 0x5280, 0x528c);
}
static bool cbStore(uint32_t r)
{
	return cbLoad(r) || cbIn(r, 0x2290, 0x2294) || cbIn(r, 0x2300, 0x235c) || cbIn(r, 0x5200, 0x521c) || cbIn(r, 0x5240, 0x525c);
}
/* NULL: fine. cuts: loads, at which the kernel has to cut the batch */
static const char *checkBatch(const uint32_t *d, uint32_t n, uint32_t *cuts, uint32_t *at, char *why, size_t whyLen)
{
#define NO(...) do { snprintf(why, whyLen, __VA_ARGS__); return why; } while (0)
	*cuts = 0;
	for (uint32_t i = 0; i < n;) {
		uint32_t h = d[i], len, op = h >> 23 & 0x3f;
		*at = i;
		if (h >> 29 == 0) {                                     /* MI */
			len = op < 0x10 && op != 0x0d ? 1 : (h & 0xff) + 2;
			if (i + len > n) NO("cut in the middle of MI %02x", op);
			switch (op) {
			case 0x00: break;
			case 0x0a: return NULL;                         /* BATCH_BUFFER_END */
			case 0x0c: if (h & 1 << 22) NO("MI_SET_PREDICATE?"); break;
			case 0x0d: case 0x1a: len = (h & 0xff) + 2; break;      /* MI_MATH */
			case 0x20: if (h & 1 << 22) NO("MI_STORE_DATA_IMM to the GGTT"); break;
			case 0x22:
				for (uint32_t k = 1; k + 1 < len; k += 2) if (!cbLoad(d[i + k])) NO("LRI %x", d[i + k]);
				(*cuts)++; break;
			case 0x24: if (h & 1 << 22) NO("SRM to the GGTT"); if (!cbStore(d[i + 1])) NO("SRM %x", d[i + 1]); break;
			case 0x29: if (h & 1 << 22) NO("LRM from the GGTT"); if (!cbLoad(d[i + 1])) NO("LRM %x", d[i + 1]); (*cuts)++; break;
			case 0x2a: if (!cbStore(d[i + 1]) || !cbLoad(d[i + 2])) NO("LRR %x -> %x", d[i + 1], d[i + 2]); (*cuts)++; break;
			default: NO("MI %02x (%08x)", op, h);
			}
		} else if (h >> 29 == 3) {                              /* render */
			uint32_t t = h >> 27 & 3, o = h >> 24 & 7, s = h >> 16 & 0xff;
			len = (h & 0xff) + 2;
			if (h >> 16 == 0x6904 || h >> 16 == 0x680b) len = 1;    /* PIPELINE_SELECT, VF_STATISTICS */
			if (h >> 16 == 0x7000 || h >> 16 == 0x7001 || h >> 16 == 0x7002) len = (h & 0xffff) + 2;
			if (i + len > n) NO("cut in the middle of %04x", h >> 16);
			if (h >> 16 == 0x6904 || h >> 16 == 0x680b || h >> 16 == 0x6101) {}
			else if (t == 2 && o == 0 && (s <= 2 || s == 4)) { if (s == 0 && d[i + 2] & 3 << 3) NO("MEDIA_VFE_STATE bits 3-4"); }
			else if (t == 2 && o == 1 && s == 5) {}
			else if (t == 3 && o == 3 && s == 0) {}                 /* 3DPRIMITIVE */
			else if (t == 3 && o == 2 && s == 0) {                  /* PIPE_CONTROL */
				if (d[i + 1] & (1 << 23 | 1 << 21 | 1 << 24 | 1 << 8)) NO("PIPE_CONTROL %08x", d[i + 1]);
				if (d[i + 1] >> 14 & 3 && d[i + 2] & 4) NO("PIPE_CONTROL to the GGTT");
			} else if (t == 3 && o == 0 && ((s >= 1 && s <= 0x33) || s == 0)) {}
			else if (t == 3 && o == 1 && (s == 0 || s == 8 || s == 0xa || s == 0xd || (s >= 0x12 && s <= 0x18))) {}
			else NO("command %04x", h >> 16);
		} else NO("client %u (%08x)", h >> 29, h);
		i += len;
	}
	NO("no MI_BATCH_BUFFER_END");
#undef NO
}
