/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_MM_H
#define ANV_LINUX_MM_H
#include <linux/types.h>
#include <linux/gfp.h>
#include <linux/mm_types.h>
#include <linux/slab.h>
#include <linux/math.h>
#define PAGE_SHIFT 12
#define PAGE_SIZE (1UL << PAGE_SHIFT)
#define PAGE_MASK (~(PAGE_SIZE - 1))
#define PAGE_ALIGN(x) ALIGN((x), PAGE_SIZE)
#define PFN_UP(x) (((x) + PAGE_SIZE - 1) >> PAGE_SHIFT)
#define PFN_DOWN(x) ((x) >> PAGE_SHIFT)
#define PFN_PHYS(x) ((phys_addr_t)(x) << PAGE_SHIFT)
#define offset_in_page(p) ((unsigned long)(p) & ~PAGE_MASK)
#define get_order(n) ((n) <= PAGE_SIZE ? 0 : (int)(64 - __builtin_clzll(((u64)(n) - 1) >> PAGE_SHIFT)))
/* page protections for vmap */
typedef struct { int cache; } pgprot_t;
#define PAGE_KERNEL ((pgprot_t){ MK_CACHE_DEFAULT })
#define PAGE_KERNEL_IO ((pgprot_t){ MK_CACHE_UNCACHED })
#define pgprot_writecombine(p) ((pgprot_t){ MK_CACHE_WC })
#define pgprot_noncached(p) ((pgprot_t){ MK_CACHE_UNCACHED })
#define VM_MAP 0x4
#define VM_IOREMAP 0x1

struct page *lk_alloc_pages(gfp_t gfp, unsigned int order);
void lk_free_pages(struct page *p, unsigned int order);
#define alloc_pages(g, o) lk_alloc_pages((g), (o))
#define alloc_page(g) lk_alloc_pages((g), 0)
#define __free_pages(p, o) lk_free_pages((p), (o))
#define __free_page(p) lk_free_pages((p), 0)
#define put_page(p) lk_free_pages((p), 0)
static inline void *page_address(const struct page *p) { return p->va; }
static inline phys_addr_t page_to_phys(const struct page *p) { return p->phys; }
static inline unsigned long page_to_pfn(const struct page *p) { return (unsigned long)(p->phys >> PAGE_SHIFT); }
#define nth_page(p, n) ((p) + (n))
static inline void *kmap(struct page *p) { return p->va; }
static inline void kunmap(struct page *p) { (void)p; }
static inline void *kmap_local_page(struct page *p) { return p->va; }
static inline void kunmap_local(const void *va) { (void)va; }
#define kmap_atomic(p) kmap(p)
#define kunmap_atomic(va) ((void)(va))
#define is_vmalloc_addr(p) false
#define set_page_dirty_lock(p) do { } while (0)
#define mark_page_accessed(p) do { } while (0)
#endif
