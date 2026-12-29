/* SPDX-License-Identifier: MIT
 * asv_heap.c against a card made of plain memory: what goes up, what comes back, and that nothing the program wrote is lost. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "asv_heap.h"
#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "util/u_inlines.h"
#include "util/u_upload_mgr.h"
struct res { struct pipe_resource b; uint8_t *d; };
static uint64_t copied;
static struct pipe_resource *mk(struct pipe_screen *s, const struct pipe_resource *t)
{ struct res *r = calloc(1, sizeof *r); r->b = *t; r->b.screen = s; pipe_reference_init(&r->b.reference, 1); r->d = calloc(1, t->width0); return &r->b; }
static void rm(struct pipe_screen *s, struct pipe_resource *r) { free(((struct res *)r)->d); free(r); }
static void *map(struct pipe_context *c, struct pipe_resource *r, unsigned l, unsigned u, const struct pipe_box *b, struct pipe_transfer **t)
{ *t = calloc(1, sizeof **t); (*t)->resource = r; (*t)->box = *b; return ((struct res *)r)->d + b->x; }
static void unmap(struct pipe_context *c, struct pipe_transfer *t) { free(t); }
static void flushr(struct pipe_context *c, struct pipe_transfer *t, const struct pipe_box *b) {}
static void copy(struct pipe_context *c, struct pipe_resource *d, unsigned dl, unsigned x, unsigned y, unsigned z, struct pipe_resource *s, unsigned sl, const struct pipe_box *b)
{ memcpy(((struct res *)d)->d + x, ((struct res *)s)->d + b->x, b->width); copied += b->width; }
#define T(x) do { if (!(x)) { printf("FAIL line %d: %s\n", __LINE__, #x); return 1; } n++; } while (0)
int main(void)
{
   int n = 0; setbuf(stdout, NULL);
   static struct pipe_screen s; static struct pipe_context c; struct asv_heap h;
   s.resource_create = mk; s.resource_destroy = rm;
   c.screen = &s; c.buffer_map = map; c.buffer_unmap = unmap; c.transfer_flush_region = flushr; c.resource_copy_region = copy; c.resource_release = u_default_resource_release;
   struct u_upload_mgr *up = u_upload_create(&c, 1 << 20, PIPE_BIND_VERTEX_BUFFER, PIPE_USAGE_STREAM, 0);
   setenv("ANASVGA_HEAP_MB", "16", 1);
   T(asv_heap_init(&h, &s));
   uint8_t *card = ((struct res *)h.res)->d;
   uint32_t a = asv_heap_alloc(&h, 3 << 20, true), b = asv_heap_alloc(&h, 100000, true), p = asv_heap_alloc(&h, 8192, false);
   T(a >= 65536 && b && p && a != b);
   T(!asv_heap_alloc(&h, 15 << 20, true));                       /* full is said, not fallen over */
   for (int i = 0; i < 3 << 20; i++) h.map[a + i] = i * 7 + (i >> 9);
   asv_heap_upload(&h, &c, up);
   T(!memcmp(card + a, h.map + a, 3 << 20));
   copied = 0; asv_heap_upload(&h, &c, up); T(copied == 0);      /* nothing changed, nothing sent */
   h.map[b + 5000] = 9; asv_heap_upload(&h, &c, up); T(copied == ASV_BLOCK && card[b + 5000] == 9);
   /* the card writes, and the program writes beside it before the bytes are fetched */
   memset(card + b, 0x55, 64); h.map[b + 100] = 3; h.map[b + 40] = h.shadow[b + 40] + 1;
   asv_heap_wrote(&h, b, 256); asv_heap_download(&h, &c);
   T(h.map[b] == 0x55 && h.map[b + 63] == 0x55 && h.map[b + 64] == 0 && h.map[b + 100] == 3);
   asv_heap_upload(&h, &c, up); T(card[b + 100] == 3 && card[b] == 0x55);
   card[a + 77] ^= 1; uint8_t want = card[a + 77]; asv_heap_wrote_all(&h); asv_heap_download(&h, &c); T(h.map[a + 77] == want);
   T(util_dynarray_num_elements(&h.wrote, struct asv_range) == 0);
   /* a piece only the card wrote, freed, then given to the program: its zeros must reach the card */
   memset(card + p, 0xee, 8192); asv_heap_free(&h, p, 8192, false);
   uint32_t q = 0; for (int i = 0; i < 300 && q != p; i++) if (!(q = asv_heap_alloc(&h, 8192, true))) break;
   T(q == p); asv_heap_upload(&h, &c, up); T(card[p] == 0 && card[p + 8191] == 0);
   asv_heap_free(&h, a, 3 << 20, true); T(asv_heap_alloc(&h, 3 << 20, true));
   asv_heap_wrote(&h, 1ull << 40, 5); T(util_dynarray_num_elements(&h.wrote, struct asv_range) == 0);
   u_upload_destroy(up); asv_heap_fini(&h);
   printf("heap: %d checks pass\n", n); return 0;
}
