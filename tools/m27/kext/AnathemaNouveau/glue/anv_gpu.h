/* SPDX-License-Identifier: MIT */
/*
 * anv_gpu.h: the GPU user client's half of the plain-C interface between the kext and nvkm (src/kext/gpuclient.cpp
 * and gpuconn.cpp above, glue/anv_gpu.c below), as anv_disp.h is for the display. Shaped like NVClean's accel.h
 * (destinal agent/nvclean-accel 33bf77d, src/accel.h) so that the user client above it stays the same code on both
 * drivers: the same AGPU_E* codes, the same objects (a connection, a buffer object, a channel) and the same calls,
 * with anv_gpu_ for nvc_accel_.
 *
 * The user client owns the interface (AnathemaGPU.h): argument checks, handle tables, sync objects, lifetime, CPU
 * mappings of system memory. This side owns the nvkm objects: per connection an nvkm client with a device object,
 * one VMM in nvkm's raw mode (the client's VA space), memory (VRAM from nvkm's RAM allocator; system memory as nvkm
 * host memory over the wired pages the user client supplies), raw page-table operations, GPFIFO channels with their
 * engine objects, and the BAR1 window for CPU mappings of VRAM. Calls come from threads that can block, never from
 * an interrupt. Every call returns 0 or a negative AGPU_E*.
 */
#ifndef ANV_GPU_H
#define ANV_GPU_H
#include <stdint.h>
#include "anv.h"
#include "../src/uapi/AnathemaGPU.h"

#ifdef __cplusplus
extern "C" {
#endif

enum {
	AGPU_OK = 0,
	AGPU_EINVAL = -1,	/* kIOReturnBadArgument */
	AGPU_ENOMEM = -2,	/* kIOReturnNoMemory */
	AGPU_ENOSPC = -3,	/* kIOReturnNoResources: VRAM, BAR1 or VA exhausted */
	AGPU_ENODEV = -4,	/* kIOReturnNoDevice: the GPU is not up, or was lost */
	AGPU_ENOSYS = -5,	/* kIOReturnUnsupported */
	AGPU_EBUSY = -6,	/* kIOReturnBusy */
	AGPU_ENOTREADY = -7,	/* kIOReturnNotReady: VM_INIT first */
	AGPU_EIO = -8,		/* kIOReturnIOError: nvkm refused (its errno is logged) */
	AGPU_EEXIST = -9,	/* kIOReturnExclusiveAccess: a VA range is taken */
};

/* the GPFIFO ring of every channel; EXEC needs one entry per push plus the kernel's completion entry */
#define ANV_GPU_GPFIFO_ENTRIES	1024u
#define ANV_GPU_VA_BITS		40	/* GM20x: 40-bit GPU virtual addresses */
#define ANV_GPU_KERNEL_VA_MIN	(16ULL << 20)	/* VM_INIT's kernel range must hold this much (channel blocks) */

typedef struct anv_gpu_conn anv_gpu_conn;	/* per connection */
typedef struct anv_gpu_bo anv_gpu_bo;		/* a memory object */
typedef struct anv_gpu_chan anv_gpu_chan;	/* a GPFIFO channel */

/* 1 when the device is up (anv_device_init succeeded) and can take user clients */
int anv_gpu_ready(struct anv_device *dev);
/* What works on this device through this side (AGPU_FEATURE_*). The user client adds the bits it implements itself
 * (sync objects, tokens, IOSurface and user-memory import). */
uint64_t anv_gpu_features(struct anv_device *dev);
int anv_gpu_device_info(anv_gpu_conn *c, struct agpu_device_info *out);
int anv_gpu_getparam(anv_gpu_conn *c, uint64_t param, uint64_t *value);
int anv_gpu_class_list(anv_gpu_conn *c, uint32_t engines, uint32_t *classes, uint32_t max, uint32_t *n);
int anv_gpu_zcull_info(anv_gpu_conn *c, struct agpu_zcull_info *out);

int anv_gpu_open(struct anv_device *dev, anv_gpu_conn **out);
void anv_gpu_close(anv_gpu_conn *c);	/* frees everything the connection still has, channels first */
int anv_gpu_vm_init(anv_gpu_conn *c, uint64_t kernel_addr, uint64_t kernel_size);

/* Memory. VRAM: nvkm's RAM allocator (kind and alignment as asked; contiguous only if it must be). System memory: the
 * user client supplies wired pages (its own buffer, an IOSurface's or a user range) as physical (DMA) addresses of
 * 4 KiB pages; the array is copied. */
int anv_gpu_bo_vram(anv_gpu_conn *c, uint64_t size, uint64_t align, uint32_t kind, int mappable, anv_gpu_bo **out);
int anv_gpu_bo_pages(anv_gpu_conn *c, const uint64_t *phys, uint64_t npages, int cached, anv_gpu_bo **out);
/* A display surface (anv_disp.h) as a VRAM BO of this connection, for the kernel's own copies into it: holds a reference
 * to its memory until anv_gpu_bo_free. */
struct anv_surface;
int anv_gpu_bo_surface(anv_gpu_conn *c, const struct anv_surface *s, anv_gpu_bo **out);
/* The CPU's view of a VRAM BO: a BAR1 range (physical address), made on first call and kept with the BO. */
int anv_gpu_bo_bar1(anv_gpu_conn *c, anv_gpu_bo *bo, uint64_t *phys, uint64_t *size);
/* after every mapping of it is gone, in any connection; c may be NULL or another connection than the one that made
 * it (an exported BO outlives its maker) */
void anv_gpu_bo_free(anv_gpu_conn *c, anv_gpu_bo *bo);

/* GPU VA (the client-managed part of the connection's VA space): map a BO range at a fixed address, unmap a range that
 * an earlier map made exactly (the user client splits partial unmaps), sparse ranges. Inside a sparse range an unmap
 * makes the pages sparse again. */
int anv_gpu_map(anv_gpu_conn *c, anv_gpu_bo *bo, uint64_t bo_offset, uint64_t va, uint64_t size, uint32_t kind);
int anv_gpu_unmap(anv_gpu_conn *c, uint64_t va, uint64_t size);
int anv_gpu_sparse(anv_gpu_conn *c, uint64_t va, uint64_t size, int on);

/* Channels: a GM20x GPFIFO channel (MAXWELL_CHANNEL_GPFIFO_A) on a runlist (AGPU_ENGINE_RUNLIST_*) with the engine
 * objects asked for; subchannels[i] <= 7 binds object i there with SET_OBJECT before the first EXEC. push appends a
 * GPFIFO entry per push plus one kernel push that releases the channel's completion value and raises a non-stall
 * interrupt, then moves GP_PUT; it returns that completion value. completed reads the last value the GPU wrote. */
int anv_gpu_chan_alloc(anv_gpu_conn *c, uint32_t runlist, const uint32_t *classes, const uint32_t *subchannels,
		       uint32_t n, anv_gpu_chan **out);
void anv_gpu_chan_free(anv_gpu_conn *c, anv_gpu_chan *ch);
uint32_t anv_gpu_chan_room(anv_gpu_chan *ch);			/* free GPFIFO entries */
int anv_gpu_chan_push(anv_gpu_chan *ch, const struct agpu_exec_push *p, uint32_t n, uint64_t *seq);
uint64_t anv_gpu_chan_completed(anv_gpu_chan *ch);
int anv_gpu_chan_error(anv_gpu_chan *ch);			/* nonzero: the channel is dead (nvkm recovered it) */
/* Kill a channel the way nvkm recovers one (errored, stopped, preempted; it stays off its runlist from then on, also
 * across a resume): system sleep, for a channel whose work did not finish before the suspend. Its object is still
 * the caller's to free. */
void anv_gpu_chan_kill(anv_gpu_chan *ch);
/* fn runs on the GPU's interrupt thread at every non-stall interrupt (completions) and when a channel dies: it must
 * only wake someone */
void anv_gpu_set_notify(struct anv_device *dev, void (*fn)(void));

/* ---- for the host tests (the fake GPU plays the GPU's part with these) --------------------------------------------- */
struct anv_gpu_chan_debug {
	int chid;			/* nvkm's channel id */
	uint64_t inst;			/* the instance block's VRAM address (what a fault names) */
	uint32_t *gpfifo;		/* the ring, CPU view */
	uint64_t gpfifo_va;		/* its GPU address */
	uint8_t *block;			/* the channel block (ring, semaphore, kernel pushes), CPU view */
	uint64_t block_va, block_size;
	uint64_t sem_va;		/* the completion value's GPU address */
	uint32_t gp_put, gp_get;	/* as USERD holds them now */
};
int anv_gpu_debug_chan(anv_gpu_chan *ch, struct anv_gpu_chan_debug *out);
void anv_gpu_debug_set_gp_get(anv_gpu_chan *ch, uint32_t get);	/* the host's GP_GET, written to USERD */
/* The PTE that translates va in the connection's VM, read back from the page table in instance memory: *pte the raw
 * 64-bit entry, *shift its page size. 0 found (the entry may be invalid or sparse), -ENOENT no page table there. */
int anv_gpu_debug_pte(anv_gpu_conn *c, uint64_t va, uint64_t *pte, int *shift);
/* the same for the BAR1 window (CPU mappings of VRAM) */
int anv_gpu_debug_bar1_pte(struct anv_device *dev, uint64_t bar1_offset, uint64_t *pte, int *shift);
uint64_t anv_gpu_debug_bo_vram(anv_gpu_bo *bo);			/* a VRAM BO's VRAM address */

#ifdef __cplusplus
}
#endif
#endif
