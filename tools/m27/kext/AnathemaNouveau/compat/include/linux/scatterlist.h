/* SPDX-License-Identifier: MIT */
/* Scatter lists: plain arrays here (no chaining), the last entry marked. */
#ifndef ANV_LINUX_SCATTERLIST_H
#define ANV_LINUX_SCATTERLIST_H
#include <linux/mm.h>
struct scatterlist {
	struct page *page;
	unsigned int offset;
	unsigned int length;
	dma_addr_t dma_address;
	unsigned int dma_length;
	bool end;
	void *buf;		/* sg_init_one: a kernel buffer without struct page */
};
struct sg_table {
	struct scatterlist *sgl;
	unsigned int nents;
	unsigned int orig_nents;
};
int lk_sg_alloc_table(struct sg_table *t, unsigned int n, gfp_t gfp);
void lk_sg_free_table(struct sg_table *t);
#define sg_alloc_table lk_sg_alloc_table
#define sg_free_table lk_sg_free_table
static inline void sg_init_table(struct scatterlist *sg, unsigned int n)
{
	for (unsigned int i = 0; i < n; i++) { sg[i].page = NULL; sg[i].offset = sg[i].length = 0; sg[i].end = false; sg[i].buf = NULL; }
	if (n) sg[n - 1].end = true;
}
static inline void sg_set_page(struct scatterlist *sg, struct page *p, unsigned int len, unsigned int off)
{
	sg->page = p; sg->length = len; sg->offset = off;
}
static inline struct page *sg_page(struct scatterlist *sg) { return sg->page; }
static inline void *sg_virt(struct scatterlist *sg) { return sg->buf ? sg->buf : (char *)sg->page->va + sg->offset; }
static inline void sg_init_one(struct scatterlist *sg, const void *buf, unsigned int len)
{
	sg_init_table(sg, 1); sg->buf = (void *)buf; sg->length = len;
}
static inline struct scatterlist *sg_next(struct scatterlist *sg) { return sg->end ? NULL : sg + 1; }
#define sg_dma_address(sg) ((sg)->dma_address)
#define sg_dma_len(sg) ((sg)->dma_length)
#define for_each_sg(sgl, sg, n, i) for ((i) = 0, (sg) = (sgl); (i) < (n); (i)++, (sg) = sg_next(sg))
#define for_each_sgtable_sg(t, sg, i) for_each_sg((t)->sgl, sg, (t)->orig_nents, i)
#define for_each_sgtable_dma_sg(t, sg, i) for_each_sg((t)->sgl, sg, (t)->nents, i)
#endif
