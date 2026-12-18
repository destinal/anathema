/* SPDX-License-Identifier: MIT */
/* An io_mapping maps the whole range write-combined once; the per-page map calls are then pointer arithmetic. */
#ifndef ANV_LINUX_IO_MAPPING_H
#define ANV_LINUX_IO_MAPPING_H
#include <linux/io.h>
#include <linux/slab.h>
struct io_mapping {
	resource_size_t base;
	unsigned long size;
	void __iomem *iomem;
};
static inline struct io_mapping *io_mapping_create_wc(resource_size_t base, unsigned long size)
{
	struct io_mapping *m = kzalloc(sizeof(*m), GFP_KERNEL);
	if (!m) return NULL;
	m->base = base; m->size = size;
	m->iomem = ioremap_wc(base, size);
	if (!m->iomem) { kfree(m); return NULL; }
	return m;
}
static inline void io_mapping_free(struct io_mapping *m) { if (m) { iounmap(m->iomem); kfree(m); } }
static inline void __iomem *io_mapping_map_wc(struct io_mapping *m, unsigned long off, unsigned long size)
{ (void)size; return (char __iomem *)m->iomem + off; }
static inline void __iomem *io_mapping_map_atomic_wc(struct io_mapping *m, unsigned long off) { return (char __iomem *)m->iomem + off; }
static inline void __iomem *io_mapping_map_local_wc(struct io_mapping *m, unsigned long off) { return (char __iomem *)m->iomem + off; }
static inline void io_mapping_unmap(void __iomem *va) { (void)va; }
static inline void io_mapping_unmap_atomic(void __iomem *va) { (void)va; }
static inline void io_mapping_unmap_local(void __iomem *va) { (void)va; }
#endif
