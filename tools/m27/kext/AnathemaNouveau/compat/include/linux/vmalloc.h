/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_VMALLOC_H
#define ANV_LINUX_VMALLOC_H
#include <linux/mm.h>
#define vmalloc(s) lk_kmalloc((s), GFP_KERNEL)
#define vzalloc(s) lk_kmalloc((s), GFP_KERNEL)
#define vmalloc_array(n, s) kmalloc_array((n), (s), GFP_KERNEL)
#define vcalloc(n, s) kmalloc_array((n), (s), GFP_KERNEL)
#define vfree(p) lk_kfree(p)
/* one contiguous kernel range over the pages (mk_map_pages) */
void *lk_vmap(struct page **pages, unsigned int count, unsigned long flags, pgprot_t prot);
void lk_vunmap(const void *va);
#define vmap lk_vmap
#define vunmap lk_vunmap
/* vmalloc memory here is kmalloc memory without struct pages: callers that need them (nvkm firmware images of type
 * NVKM_FIRMWARE_IMG_SGT, used by GSP/ACR, not by milestone 1) get NULL and fail cleanly. */
static inline struct page *vmalloc_to_page(const void *va) { (void)va; return NULL; }
#endif
