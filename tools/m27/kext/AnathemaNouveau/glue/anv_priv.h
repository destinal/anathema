/* SPDX-License-Identifier: MIT */
/*
 * anv_priv.h: what glue/anv.c and glue/anv_disp.c share inside anv-nvkm.o. Not part of the kext interface (anv.h,
 * anv_disp.h); built with nvkm's include paths.
 */
#ifndef ANV_PRIV_H
#define ANV_PRIV_H
#include <core/device.h>
#include <core/pci.h>
#include <linux/pci.h>
#include "anv.h"
#include "anv_disp.h"

struct anv_disp;
struct anv_gpu_dev;

struct anv_device {
	struct nvkm_device_pci npci;	/* .device is the nvkm device */
	struct pci_dev pdev;
	struct anv_pci_desc desc;
	char cfg[128];
	char dbg[128];
	u64 handle;			/* nvkm's device handle (nvkm_device_find), for the display client */
	u32 boot0;
	int inited;
	int init_error;
	struct anv_disp *disp;		/* the display client, created on first use (anv_disp.c) */
	struct anv_gpu_dev *gpu;	/* the GPU user client's device state, from the first connection (anv_gpu.c) */
	/* system sleep (anv.c) */
	int suspended;
	u32 resumes;
	int resume_posted, resume_vram_lost;
	struct {			/* VRAM written before a suspend, compared after the resume */
		struct nvkm_memory *memory;
		struct nvkm_vma *vma;
		void __iomem *map;
		u32 pattern[16];
	} canary;
};

/* Destroy the display client (its objects and channels: every head goes dark) if there is one; final (device
 * destroy) also frees the surfaces still allocated. The next anv_disp_* call after anv_device_init rebuilds it. */
void anv_disp_teardown(struct anv_device *adev, int final);
/* Drop the GPU user client's device state (the fifo reference and its non-stall notifier). Every connection must be
 * closed before (the kext closes its user clients first). */
void anv_gpu_teardown(struct anv_device *adev);
/* System sleep: every GPU connection's nvkm objects suspended (nvkm_object_fini NVKM_SUSPEND: channels off their
 * runlists, nothing freed) and the non-stall interrupt released; 0, or nvkm's error with every connection running
 * again. resume: the interrupt back and every connection's objects initialised again (channels nvkm did not mark
 * errored back on their runlists); how many connections failed to come back. */
int anv_gpu_suspend(struct anv_device *adev);
int anv_gpu_resume(struct anv_device *adev);
/* A new reference to the VRAM behind a display surface (anv_disp_surface_alloc), NULL if it is gone (the device went
 * away under it). anv_gpu_bo_surface maps it into a kernel VM for the display's copies. */
struct nvkm_memory *anv_disp_surface_memory(const struct anv_surface *s);
#endif
