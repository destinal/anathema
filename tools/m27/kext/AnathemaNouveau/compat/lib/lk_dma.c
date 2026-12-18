/* SPDX-License-Identifier: MIT */
/* DMA memory and pages on mk_dma (see include/linux/dma-mapping.h). */
#include <linux/kernel.h>
#include <linux/dma-mapping.h>
#include <linux/vmalloc.h>
#include <linux/scatterlist.h>
#include <linux/list.h>
#include <linux/spinlock.h>

/* the device's DMA address width from its mask (nvkm sets it); 32 bits when unset, as Linux */
static unsigned int lk_dma_bits(struct device *dev)
{
	u64 m = dev && dev->dma_mask ? *dev->dma_mask : DMA_BIT_MASK(32);
	if (dev && dev->coherent_dma_mask && dev->coherent_dma_mask < m)
		m = dev->coherent_dma_mask;
	return m == ~0ULL ? 64 : (unsigned int)fls64(m);
}

/* dma_alloc_coherent's caller frees by virtual address: keep the mk_dma handle behind it */
struct lk_dma_rec {
	struct list_head head;
	void *va;
	mk_dma *dma;
};
static LIST_HEAD(lk_dma_list);
static DEFINE_SPINLOCK(lk_dma_lock);

void *lk_dma_alloc(struct device *dev, size_t size, dma_addr_t *handle, gfp_t gfp, int cache)
{
	struct lk_dma_rec *r = kzalloc(sizeof(*r), gfp);
	if (!r)
		return NULL;
	r->dma = mk_dma_alloc(PAGE_ALIGN(size), 1, cache, lk_dma_bits(dev));
	if (!r->dma) {
		kfree(r);
		return NULL;
	}
	r->va = mk_dma_va(r->dma);
	mk_memset(r->va, 0, PAGE_ALIGN(size));
	*handle = mk_dma_page(r->dma, 0);
	spin_lock(&lk_dma_lock);
	list_add(&r->head, &lk_dma_list);
	spin_unlock(&lk_dma_lock);
	return r->va;
}

void lk_dma_free(struct device *dev, size_t size, void *va, dma_addr_t handle)
{
	struct lk_dma_rec *r, *found = NULL;
	(void)dev; (void)size; (void)handle;
	if (!va)
		return;
	spin_lock(&lk_dma_lock);
	list_for_each_entry(r, &lk_dma_list, head) {
		if (r->va == va) {
			list_del(&r->head);
			found = r;
			break;
		}
	}
	spin_unlock(&lk_dma_lock);
	if (!found) {
		WARN(1, "dma free of unknown memory %p", va);
		return;
	}
	mk_dma_free(found->dma);
	kfree(found);
}

/* 2^order contiguous pages; the struct pages are an array so page + i works. GFP_DMA32 pages sit below 4 GiB,
 * others below 1 TiB (40 bits: every GPU nvkm drives on PCs addresses at least that much). */
struct page *lk_alloc_pages(gfp_t gfp, unsigned int order)
{
	unsigned int n = 1u << order, i;
	struct page *p = kcalloc(n, sizeof(*p), GFP_KERNEL);
	mk_dma *d;
	if (!p)
		return NULL;
	d = mk_dma_alloc((u64)PAGE_SIZE << order, 1, MK_CACHE_DEFAULT, (gfp & (__GFP_DMA32 | __GFP_DMA)) ? 32 : 40);
	if (!d) {
		kfree(p);
		return NULL;
	}
	mk_memset(mk_dma_va(d), 0, (size_t)PAGE_SIZE << order);
	for (i = 0; i < n; i++) {
		p[i].va = (char *)mk_dma_va(d) + ((size_t)i << PAGE_SHIFT);
		p[i].phys = mk_dma_page(d, i);
		p[i].dma = i ? NULL : d;
		p[i].order = order;
	}
	return p;
}

void lk_free_pages(struct page *p, unsigned int order)
{
	(void)order;
	if (!p)
		return;
	mk_dma_free(p->dma);
	kfree(p);
}

void *lk_vmap(struct page **pages, unsigned int count, unsigned long flags, pgprot_t prot)
{
	uint64_t *phys = kmalloc_array(count, sizeof(*phys), GFP_KERNEL);
	void *va;
	(void)flags;
	if (!phys)
		return NULL;
	for (unsigned int i = 0; i < count; i++)
		phys[i] = pages[i]->phys;
	va = mk_map_pages(phys, count, prot.cache);
	kfree(phys);
	return va;
}

void lk_vunmap(const void *va)
{
	if (va)
		mk_unmap((void *)va);
}

int lk_sg_alloc_table(struct sg_table *t, unsigned int n, gfp_t gfp)
{
	t->sgl = kcalloc(n, sizeof(*t->sgl), gfp);
	if (!t->sgl)
		return -ENOMEM;
	sg_init_table(t->sgl, n);
	t->nents = t->orig_nents = n;
	return 0;
}

void lk_sg_free_table(struct sg_table *t)
{
	kfree(t->sgl);
	t->sgl = NULL;
	t->nents = t->orig_nents = 0;
}

int lk_dma_map_sgtable(struct device *d, struct sg_table *t)
{
	struct scatterlist *sg;
	unsigned int i;
	(void)d;
	for_each_sg(t->sgl, sg, t->orig_nents, i) {
		if (!sg->page)
			return -EINVAL;
		sg->dma_address = sg->page->phys + sg->offset;
		sg->dma_length = sg->length;
	}
	t->nents = t->orig_nents;
	return 0;
}
