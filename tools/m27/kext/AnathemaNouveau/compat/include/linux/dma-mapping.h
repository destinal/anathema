/* SPDX-License-Identifier: MIT */
/* DMA on mk_dma. There is no IOMMU between the GPU and memory here, so a DMA address is the physical address and
 * mapping a page is reading its address; x86 DMA is cache-coherent, so the sync calls do nothing. */
#ifndef ANV_LINUX_DMA_MAPPING_H
#define ANV_LINUX_DMA_MAPPING_H
#include <linux/device.h>
#include <linux/mm.h>
#include <linux/scatterlist.h>
#include <linux/err.h>
enum dma_data_direction { DMA_BIDIRECTIONAL = 0, DMA_TO_DEVICE = 1, DMA_FROM_DEVICE = 2, DMA_NONE = 3 };
#define DMA_MAPPING_ERROR (~(dma_addr_t)0)
#define DMA_BIT_MASK(n) (((n) == 64) ? ~0ULL : ((1ULL << (n)) - 1))
#define DMA_ATTR_SKIP_CPU_SYNC (1UL << 5)
#define DMA_ATTR_WRITE_COMBINE (1UL << 2)
#define DMA_ATTR_NO_KERNEL_MAPPING (1UL << 4)

void *lk_dma_alloc(struct device *dev, size_t size, dma_addr_t *handle, gfp_t gfp, int cache);
void lk_dma_free(struct device *dev, size_t size, void *va, dma_addr_t handle);
#define dma_alloc_coherent(d, s, h, g) lk_dma_alloc((d), (s), (h), (g), MK_CACHE_DEFAULT)
#define dma_free_coherent(d, s, va, h) lk_dma_free((d), (s), (va), (h))
#define dma_alloc_noncoherent(d, s, h, dir, g) lk_dma_alloc((d), (s), (h), (g), MK_CACHE_DEFAULT)
#define dma_free_noncoherent(d, s, va, h, dir) lk_dma_free((d), (s), (va), (h))
#define dma_alloc_wc(d, s, h, g) lk_dma_alloc((d), (s), (h), (g), MK_CACHE_WC)
#define dma_free_wc(d, s, va, h) lk_dma_free((d), (s), (va), (h))
#define dma_alloc_attrs(d, s, h, g, a) lk_dma_alloc((d), (s), (h), (g), ((a) & DMA_ATTR_WRITE_COMBINE) ? MK_CACHE_WC : MK_CACHE_DEFAULT)
#define dma_free_attrs(d, s, va, h, a) lk_dma_free((d), (s), (va), (h))

static inline dma_addr_t dma_map_page(struct device *d, struct page *p, size_t off, size_t size, enum dma_data_direction dir)
{ (void)d; (void)size; (void)dir; return p->phys + off; }
#define dma_map_page_attrs(d, p, o, s, dir, a) dma_map_page(d, p, o, s, dir)
static inline void dma_unmap_page(struct device *d, dma_addr_t a, size_t s, enum dma_data_direction dir)
{ (void)d; (void)a; (void)s; (void)dir; }
#define dma_unmap_page_attrs(d, a, s, dir, attrs) dma_unmap_page(d, a, s, dir)
static inline int dma_mapping_error(struct device *d, dma_addr_t a) { (void)d; return a == DMA_MAPPING_ERROR ? -ENOMEM : 0; }
#define dma_sync_single_for_cpu(d, a, s, dir) do { } while (0)
#define dma_sync_single_for_device(d, a, s, dir) do { } while (0)
#define dma_sync_sgtable_for_cpu(d, t, dir) do { } while (0)
#define dma_sync_sgtable_for_device(d, t, dir) do { } while (0)
/* scatter lists of pages (or one sg_init_one buffer, whose address the caller set) */
int lk_dma_map_sgtable(struct device *d, struct sg_table *t);
#define dma_map_sgtable(d, t, dir, attrs) lk_dma_map_sgtable((d), (t))
#define dma_unmap_sgtable(d, t, dir, attrs) do { } while (0)
#define dma_map_sg(d, sg, n, dir) ({ struct sg_table __t = { (sg), (n), (n) }; lk_dma_map_sgtable((d), &__t) ? 0 : (n); })
#define dma_unmap_sg(d, sg, n, dir) do { } while (0)
static inline int dma_set_mask(struct device *d, u64 m) { d->dma_mask_store = m; d->dma_mask = &d->dma_mask_store; return 0; }
static inline int dma_set_coherent_mask(struct device *d, u64 m) { d->coherent_dma_mask = m; return 0; }
static inline int dma_set_mask_and_coherent(struct device *d, u64 m) { dma_set_mask(d, m); return dma_set_coherent_mask(d, m); }
static inline u64 dma_get_mask(struct device *d) { return d->dma_mask ? *d->dma_mask : DMA_BIT_MASK(32); }
static inline bool dma_addressing_limited(struct device *d) { (void)d; return false; }
#endif
