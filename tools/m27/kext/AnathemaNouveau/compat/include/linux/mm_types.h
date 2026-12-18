/* SPDX-License-Identifier: MIT */
/* struct page: the shim's page is one wired 4 KiB mk_dma allocation, with its kernel address and its physical
 * (= DMA, no IOMMU) address. */
#ifndef ANV_LINUX_MM_TYPES_H
#define ANV_LINUX_MM_TYPES_H
#include <linux/types.h>
#include <mk.h>
struct page {
	void *va;
	u64 phys;
	mk_dma *dma;
	unsigned int order;
};
#endif
