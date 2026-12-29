// The checker of AnathemaBDW (HGT_GEN 8) or AnathemaHSW for the stand-in without a chip, as the kernel calls it. SPDX-License-Identifier: MIT
#include "AnathemaHSW/hgt_parse.cpp"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
struct Seg { uint64_t va, size; const void *p; };
struct Ctx { const Seg *s; int n; std::unique_ptr<uint32_t[]> *c; };
static unsigned good, bad;
extern "C" const char *check8(const Seg *s, int n, uint64_t start, uint32_t bytes, uint32_t *at)
{
	static bool once; if (!once) { once = true; atexit([] { fprintf(stderr, "CHECK %u accepted %u refused\n", good, bad); }); }
	static std::unique_ptr<uint32_t[]> chunk[16], prog(new uint32_t[HP_PROG_MAX]), page(new uint32_t[1024]);
	static char why[128];
	Ctx x = {s, n, chunk}; HgtParse p{};
	p.ctx = &x; p.prog = prog.get(); p.page = page.get(); p.limit = 9 * HP_CHUNK; p.base = 0x80000000u; p.compute = true;
	p.fetch = [](void *c, uint32_t va, uint32_t *to) {
		Ctx *x = (Ctx *)c;
		for (int i = 0; i < x->n; i++) if (va >= x->s[i].va && va + 4096ull <= x->s[i].va + x->s[i].size) { memcpy(to, (const char *)x->s[i].p + (va - x->s[i].va), 4096); return true; }
		return false;
	};
	p.chunk = [](void *c, uint32_t k) -> uint32_t * { Ctx *x = (Ctx *)c; if (k >= 16) return nullptr; if (!x->c[k]) x->c[k].reset(new uint32_t[HP_CHUNK]); return x->c[k].get(); };
	if ((start | (start + bytes)) >> 31) { bad++; *at = (uint32_t)start; return "batch above 2 GB"; }
	hgtParseBegin(&p); int e = hgtParseBatch(&p, (uint32_t)start, bytes); if (!e) e = hgtParseEnd(&p);
	if (!e) { good++; return nullptr; }
	bad++; *at = p.badVa; snprintf(why, sizeof why, "%s, command %08x", p.why ? p.why : "memory", p.badCmd);
	return why;
}
