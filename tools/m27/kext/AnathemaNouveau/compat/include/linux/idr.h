/* SPDX-License-Identifier: MIT */
/* IDR/IDA: integer ids mapped to pointers. A growable array (nvkm keeps few ids); own implementation. */
#ifndef ANV_LINUX_IDR_H
#define ANV_LINUX_IDR_H
#include <linux/types.h>
#include <linux/gfp.h>
struct idr {
	void **ptrs;
	unsigned int size;	/* slots allocated */
	unsigned int base;
	unsigned int next;	/* for idr_alloc_cyclic */
};
#define IDR_INIT(name) { NULL, 0, 0, 0 }
#define DEFINE_IDR(name) struct idr name = IDR_INIT(name)
static inline void idr_init(struct idr *idr) { idr->ptrs = NULL; idr->size = idr->base = idr->next = 0; }
static inline void idr_init_base(struct idr *idr, int base) { idr_init(idr); idr->base = base; }
/* the lowest free id in [start, end) (end <= 0: no limit), or -ENOSPC/-ENOMEM */
int idr_alloc(struct idr *idr, void *ptr, int start, int end, gfp_t gfp);
int idr_alloc_cyclic(struct idr *idr, void *ptr, int start, int end, gfp_t gfp);
void *idr_find(const struct idr *idr, unsigned long id);
void *idr_remove(struct idr *idr, unsigned long id);
void *idr_replace(struct idr *idr, void *ptr, unsigned long id);
void idr_destroy(struct idr *idr);
static inline bool idr_is_empty(const struct idr *idr)
{
	for (unsigned int i = 0; i < idr->size; i++) if (idr->ptrs[i]) return false;
	return true;
}
void *idr_get_next(const struct idr *idr, int *nextid);
#define idr_for_each_entry(idr, entry, id) \
	for ((id) = 0; ((entry) = idr_get_next((idr), &(id))) != NULL; (id) += 1U)
static inline void idr_preload(gfp_t gfp) { (void)gfp; }
static inline void idr_preload_end(void) { }

struct ida { struct idr idr; };
#define DEFINE_IDA(name) struct ida name = { IDR_INIT(name) }
static inline void ida_init(struct ida *ida) { idr_init(&ida->idr); }
/* ids in [min, max] inclusive */
int ida_alloc_range(struct ida *ida, unsigned int min, unsigned int max, gfp_t gfp);
static inline int ida_alloc(struct ida *ida, gfp_t gfp) { return ida_alloc_range(ida, 0, 0x7fffffff, gfp); }
static inline int ida_alloc_min(struct ida *ida, unsigned int min, gfp_t gfp) { return ida_alloc_range(ida, min, 0x7fffffff, gfp); }
static inline int ida_alloc_max(struct ida *ida, unsigned int max, gfp_t gfp) { return ida_alloc_range(ida, 0, max, gfp); }
void ida_free(struct ida *ida, unsigned int id);
static inline void ida_destroy(struct ida *ida) { idr_destroy(&ida->idr); }
#define ida_simple_get(ida, s, e, g) ida_alloc_range((ida), (s), (e) ? (e) - 1 : 0x7fffffff, (g))
#define ida_simple_remove(ida, id) ida_free((ida), (id))
#endif
