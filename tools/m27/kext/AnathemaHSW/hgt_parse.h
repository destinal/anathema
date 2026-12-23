// Copies a client's batch into the kernel's memory and checks every command of the copy. Only the copy ever runs, so what the client
// does to its own afterwards doesn't matter. What isn't on the lists is refused, and with it the whole job.
// The chip keeps a client's batch from writing registers and the GGTT, but lets it read any register; and it ignores loads of the
// registers that indirect draws need. So the copy is cut at each load: the kernel's ring does that one between two pieces.
// It doesn't see what shaders do. Known: a shader that asks for a child thread can hang the engine (compute, pixel, vertex; about half of the
// tries), with batches that look like any other; such a job is stopped by the clock. In the runs that didn't hang
// the job waited for the child, as far as they could show it (README).
// SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>

enum {
	HP_COPY_MAX = 8 << 18,              // dwords of copy a job may have (8 MB)
	HP_PROG_MAX = 131072,               // dwords for the ring in one job
	HP_LOADS_MAX = 40960, HP_STARTS_MAX = 1024, HP_DEPTH = 4,
	HP_CHUNK = 1 << 18,                 // dwords (1 MB): the copy's memory comes in such pieces
};
enum { HP_OK = 0, HP_REFUSED, HP_NOMAP, HP_LONG, HP_NOMEM };

struct HgtParse {
	// filled in by the caller
	void *ctx;
	bool (*fetch)(void *ctx, uint32_t va, uint32_t *page);          // copies the client's 4 KB at va. False: nothing mapped there
	uint32_t *(*chunk)(void *ctx, uint32_t n);                      // memory for dwords [n * HP_CHUNK, (n + 1) * HP_CHUNK) of the copy's space
	uint32_t first, limit;              // dwords in that space: the job's part, first even
	uint32_t base;                      // GGTT address of that space
	uint32_t *prog;                     // HP_PROG_MAX dwords: what the ring does
	uint32_t *page;                     // 1024 dwords for one page of the client's
	bool compute;                       // in: a job of this connection before has set up the compute pipeline. out: also this one
	// state and result
	uint32_t at, progLen;               // where the copy goes on; the ring's part
	uint32_t loads, starts, start;      // start: of the piece that is being written
	uint32_t pageVa, *out, outChunk;
	uint32_t badVa, badCmd;             // where and what, when refused
	const char *why;
};
void hgtParseBegin(HgtParse *p);
int hgtParseBatch(HgtParse *p, uint32_t va, uint32_t bytes);        // one more batch of the job
int hgtParseEnd(HgtParse *p);
