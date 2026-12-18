/* SPDX-License-Identifier: MIT */
/* Allocation flags. Every allocation may block (mk_alloc) and is zero-filled; only __GFP_DMA32 changes anything (a
 * page the device must reach below 4 GiB). */
#ifndef ANV_LINUX_GFP_H
#define ANV_LINUX_GFP_H
#include <linux/types.h>
#define __GFP_DMA 0x01u
#define __GFP_HIGHMEM 0x02u
#define __GFP_DMA32 0x04u
#define __GFP_ZERO 0x100u
#define __GFP_NOWARN 0x200u
#define __GFP_RETRY_MAYFAIL 0x400u
#define __GFP_NORETRY 0x800u
#define __GFP_NOFAIL 0x1000u
#define __GFP_COMP 0x2000u
#define __GFP_RECLAIM 0x4000u
#define __GFP_ACCOUNT 0x8000u
#define GFP_ATOMIC 0x10000u
#define GFP_NOWAIT 0x20000u
#define GFP_KERNEL 0x40000u
#define GFP_NOFS GFP_KERNEL
#define GFP_NOIO GFP_KERNEL
#define GFP_USER GFP_KERNEL
#define GFP_HIGHUSER GFP_KERNEL
#define GFP_HIGHUSER_MOVABLE GFP_KERNEL
#define GFP_DMA __GFP_DMA
#define GFP_DMA32 __GFP_DMA32
#define GFP_TRANSHUGE GFP_KERNEL
#define GFP_KERNEL_ACCOUNT GFP_KERNEL
#endif
