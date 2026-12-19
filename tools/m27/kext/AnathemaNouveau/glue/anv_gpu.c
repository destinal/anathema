/* SPDX-License-Identifier: MIT */
/*
 * anv_gpu.c: the GPU user client's interface (anv_gpu.h) on nvkm, for GM20x.
 *
 * Written against nvkm's objects and the MIT class headers only; the user-visible semantics (VM_INIT/VM_BIND/EXEC,
 * sparse ranges, completion) come from AnathemaGPU.h and docs/GPU-INTERFACE.md, nothing from nouveau's DRM side. The
 * pieces:
 *
 *   Connection. One nvkm client per connection ("anv-gpu"), talking to nvkm through nvkm_ioctl as an nvif client
 *   would (as the display client in anv_disp.c does): a device object (NV_DEVICE), then per channel a
 *   MAXWELL_CHANNEL_GPFIFO_A object and its engine objects under it.
 *
 *   VA space. VM_INIT makes one nvkm VMM for the connection with the mmu's own constructor in managed mode: the client
 *   manages [0, kernel_addr) and [kernel_addr + kernel_size, 2^40) with nvkm's raw page-table operations
 *   (nvkm_vmm_raw_get/put/unmap/sparse and nvkm_memory_map on a vma of our own, as nvkm's raw user-VMM methods in
 *   mmu/uvmm.c do), and nvkm allocates channel memory in [kernel_addr, + kernel_size) with nvkm_vmm_get. The channel
 *   class finds the VMM by handle through nvkm_uvmm_search, which this file answers from its own table (mmu/uvmm.c,
 *   the NVIF user-VMM class, is not built). Each raw mapping is recorded with the page size it was made with (its
 *   page tables are referenced per page size), so the unmap uses the same one. Page size: the largest the backing
 *   memory and the range's alignment allow (128 KiB VRAM pages or 4 KiB). Mappings are made with nvkm's "no
 *   compression" flag, so compressible kinds degrade to their uncompressed twins (AGPU_FEATURE_COMPRESSION is clear).
 *
 *   Memory. VRAM: nvkm_mem_new_type on a VRAM memory type (nvkm's RAM allocator); CPU access through a BAR1 mapping
 *   (the mmu's umap) made on first use. System memory: nvkm host memory (NVKM_MEM_TARGET_HOST, snooped) over the
 *   caller's DMA addresses, which nvkm keeps by pointer, so the array lives with the BO.
 *
 *   Channels. GM20x has no user-mode doorbell: every EXEC is a kernel call. nvkm's gm200 fifo keeps each channel's
 *   USERD in its own BAR1 polling area (gk104_chan_userd: bar = BAR1, 0x200 bytes per channel), so GP_PUT is written
 *   there (USERD GP_GET 0x88, GP_PUT 0x8c: NVIDIA's open class header clb06f.h, Nvb06fControl). The rest of a
 *   channel is one 64 KiB block of system memory mapped into the connection's kernel range: the completion value,
 *   the GPFIFO ring (1024 entries), the SET_OBJECT prologue and the kernel's completion pushes. GPFIFO entries
 *   (clb06f.h GP_ENTRY0/1): GET 31:2 of entry 0, GET_HI 7:0, LENGTH (dwords) 30:10 and SYNC_WAIT 31 of entry 1.
 *   EXEC appends one entry per push, then one for a kernel push that releases the next completion value with a
 *   4-byte semaphore release after the work (cl906f.h SEMAPHOREA-D: RELEASE, RELEASE_WFI_EN, RELEASE_SIZE_4BYTE) and
 *   raises a non-stall interrupt (NON_STALL_INTERRUPT), then writes GP_PUT. The 32-bit value is widened against the
 *   last one pushed. nvkm turns the non-stall interrupt into its fifo nonstall event, which wakes the user client's
 *   completion thread; a channel nvkm recovers (MMU fault, PBDMA error) is errored, which its chid event reports.
 *
 *   Engines. Copy (gm200 CE, MAXWELL_DMA_COPY_A) needs no firmware. Graphics and compute (gr, gm200) need NVIDIA's
 *   signed ACR/FECS/GPCCS firmware (the kext's firmware store: the installer's copy, or a local build's embedded one;
 *   src/kext/firmware.h): gr is constructed only when the chip's whole set is there and checks, comes up
 *   with the first connection (gpu_dev_up: secure boot) and then gives the GR runlist, its classes (3D 0xb197,
 *   compute 0xb1c0, 2D, inline-to-memory) and GRAPH_UNITS. ZCULL geometry stays unanswered: nvkm has no interface
 *   for it in this version.
 */
#include <core/client.h>
#include <core/ioctl.h>
#include <core/memory.h>
#include <core/event.h>
#include <core/mm.h>
#include <core/gpuobj.h>
#include <subdev/bar.h>
#include <subdev/fb.h>
#include <subdev/mmu.h>
#include <subdev/timer.h>
#include <subdev/top.h>
#include <subdev/mmu/mem.h>
#include <subdev/mmu/vmm.h>
#include <engine/fifo.h>
#include <engine/fifo/chan.h>
#include <engine/fifo/cgrp.h>
#include <engine/fifo/runl.h>
#include <engine/fifo/chid.h>
#include <engine/gr.h>
#include <engine/gr/gf100.h>
#include <nvif/class.h>
#include <nvif/ioctl.h>
#include <nvif/if0020.h>
#include <nvif/if000a.h>
#include <nvif/if900b.h>
#include <nvif/if900d.h>
#include <nvhw/drf.h>
#include <nvhw/class/cl906f.h>
#include "anv_priv.h"
#include "anv_gpu.h"

/* the channel block: system memory, mapped for the CPU and into the connection's kernel VA range */
#define CHAN_BLOCK		0x10000ULL
#define CHAN_SEM		0x0000		/* the 32-bit completion value */
#define CHAN_GPFIFO		0x1000		/* ANV_GPU_GPFIFO_ENTRIES * 8 */
#define CHAN_PROLOGUE		0x3000		/* SET_OBJECT for the subchannels, once */
#define CHAN_SLOTS		0x4000		/* kernel pushes: one completion release per EXEC */
#define SLOT_SIZE		32u
#define SLOTS			((u32)((CHAN_BLOCK - CHAN_SLOTS) / SLOT_SIZE))

/* NVIDIA's open-gpu-doc class header clb06f.h (MIT): Nvb06fControl and the GP_ENTRY fields */
#define USERD_GP_GET		0x88
#define USERD_GP_PUT		0x8c
#define GP_ENTRY1_GET_HI(v)	((u32)((v) >> 32) & 0xff)
#define GP_ENTRY1_LENGTH(dw)	((u32)(dw) << 10)
#define GP_ENTRY1_SYNC_WAIT	0x80000000u
#define GP_LENGTH_MAX		((1u << 21) - 1)	/* dwords, LENGTH 30:10 */
#define SET_OBJECT		0x0000		/* subchannel method 0 (cl9097.h, cla0b5.h SET_OBJECT) */

#define VMM_HANDLE		1		/* the connection's VMM, for nvkm_uvmm_search */

struct anv_gpu_map {
	struct list_head head;
	u64 va, size;
	u8 refd;			/* index in vmm->func->page[] the page tables were referenced for */
	struct anv_gpu_bo *bo;
};

struct anv_gpu_sparse {
	struct list_head head;
	u64 va, size;
};

struct anv_gpu_conn {
	struct anv_device *adev;
	struct nvkm_client *client;
	struct mutex mutex;		/* the lists and the kernel VA allocations */
	u64 next_token;
	u64 device_token;
	struct nvkm_vmm *vmm;		/* after VM_INIT */
	u64 kaddr, ksize;
	struct list_head maps;
	struct list_head sparses;
	struct list_head chans;
	struct list_head head;		/* every connection (nvkm_uvmm_search) */
};

struct anv_gpu_bo {
	struct anv_device *adev;	/* a BO may outlive the connection that made it (export) */
	struct nvkm_memory *memory;
	u64 size;
	bool vram;
	u8 kind;			/* VRAM: the kind of its BAR1 mapping (uncompressed) */
	dma_addr_t *dma;		/* system memory: the pages, kept by nvkm by pointer */
	u64 npages;
	struct nvkm_vma *bar1;
	u64 bar1_phys;
};

struct anv_gpu_chan {
	struct anv_gpu_conn *c;
	struct list_head head;
	u64 token;			/* the channel object */
	u64 obj[8];
	u32 nobj;
	struct nvkm_chan *chan;
	struct nvkm_memory *mem;	/* the channel block */
	struct nvkm_vma *vma;
	u8 *cpu;
	u64 gpu;
	u32 put;			/* GPFIFO index of the next entry */
	u64 seq;			/* last completion value pushed */
	u32 prologue_dwords;
	bool prologue_done;
	struct nvkm_event_ntfy killed;
	atomic_t dead;
};

/* per device: the fifo held up while GPU clients may exist, and the non-stall event */
struct anv_gpu_dev {
	struct nvkm_engine *fifo;
	struct nvkm_engine *gr;		/* referenced (so initialised: secure boot ran) when it came up */
	int gr_ret;			/* why it did not (0: it did, or there is no gr) */
	struct nvkm_event_ntfy nonstall;
	bool nonstall_on;
};

static LIST_HEAD(anv_gpu_conns);
static DEFINE_SPINLOCK(anv_gpu_conns_lock);
static void (*anv_gpu_notify_fn)(void);

static struct nvkm_device *conn_device(struct anv_gpu_conn *c) { return &c->adev->npci.device; }

static int to_agpu(int e)
{
	switch (e) {
	case 0: return AGPU_OK;
	case -EINVAL: case -ERANGE: case -EFAULT: return AGPU_EINVAL;
	case -ENOMEM: return AGPU_ENOMEM;
	case -ENOSPC: return AGPU_ENOSPC;
	case -ENODEV: case -ENOENT: return AGPU_ENODEV;
	case -ENOSYS: return AGPU_ENOSYS;
	case -EBUSY: return AGPU_EBUSY;
	case -EEXIST: return AGPU_EEXIST;
	default:
		mk_log("anv-gpu: nvkm returned %d", e);
		return AGPU_EIO;
	}
}

/* ---- nvkm_ioctl, as an nvif client sends it (the same packets as anv_disp.c) ---- */
static int gpu_ioctl(struct anv_gpu_conn *c, u8 type, u64 object, void *args, u32 argc)
{
	struct nvif_ioctl_v0 *io;
	u32 size = sizeof(*io) + argc;
	int ret;

	if (!(io = kzalloc(size, GFP_KERNEL)))
		return -ENOMEM;
	io->version = 0;
	io->type = type;
	io->owner = NVIF_IOCTL_V0_OWNER_ANY;
	io->object = object;
	if (argc)
		memcpy(io->data, args, argc);
	ret = nvkm_ioctl(c->client, io, size, NULL);
	if (argc)
		memcpy(args, io->data, argc);
	kfree(io);
	return ret;
}

static int obj_new(struct anv_gpu_conn *c, u64 parent, u32 handle, s32 oclass, void *args, u32 argc, u64 *token)
{
	struct nvif_ioctl_new_v0 *nw;
	u32 size = sizeof(*nw) + argc;
	int ret;

	if (!(nw = kzalloc(size, GFP_KERNEL)))
		return -ENOMEM;
	nw->version = 0;
	nw->object = ++c->next_token;
	nw->handle = handle;
	nw->oclass = oclass;
	if (argc)
		memcpy(nw->data, args, argc);
	ret = gpu_ioctl(c, NVIF_IOCTL_V0_NEW, parent, nw, size);
	if (ret == 0) {
		*token = nw->object;
		if (argc)
			memcpy(args, nw->data, argc);
	}
	kfree(nw);
	return ret;
}

static void obj_del(struct anv_gpu_conn *c, u64 *token)
{
	if (*token) {
		gpu_ioctl(c, NVIF_IOCTL_V0_DEL, *token, NULL, 0);
		*token = 0;
	}
}

static int client_event(u64 token, void *argv, u32 argc) { return 0; }

/* the memory type of nvkm's mmu with every flag in want and none in refuse; one without NVKM_MEM_KIND first */
static int mmu_type(struct nvkm_mmu *mmu, u8 want, u8 refuse)
{
	int i, any = -1;
	for (i = 0; i < mmu->type_nr; i++) {
		u8 t = mmu->type[i].type;
		if ((t & want) != want || (t & refuse))
			continue;
		if (!(t & NVKM_MEM_KIND))
			return i;
		if (any < 0)
			any = i;
	}
	return any;
}

/* ---- the VMM table nvkm_uvmm_search answers from ---- */
/* The channel class (fifo/uchan.c) looks the VMM a channel runs in up by the handle in its arguments. The NVIF
 * user-VMM class (mmu/uvmm.c) is not built: every VMM of a GPU client is its connection's, at VMM_HANDLE. The
 * caller owns the returned reference (uchan drops it). */
struct nvkm_vmm *nvkm_uvmm_search(struct nvkm_client *client, u64 handle)
{
	struct nvkm_vmm *vmm = NULL;
	struct anv_gpu_conn *c;

	spin_lock(&anv_gpu_conns_lock);
	list_for_each_entry(c, &anv_gpu_conns, head) {
		if (c->client == client && handle == VMM_HANDLE && c->vmm) {
			vmm = nvkm_vmm_ref(c->vmm);
			break;
		}
	}
	spin_unlock(&anv_gpu_conns_lock);
	return vmm ? vmm : ERR_PTR(-ENOENT);
}

/* ---- device ---- */
static int nonstall_ntfy(struct nvkm_event_ntfy *ntfy, u32 bits)
{
	void (*fn)(void) = READ_ONCE(anv_gpu_notify_fn);
	if (fn)
		fn();
	return NVKM_EVENT_KEEP;
}

/* The fifo engine is held (initialised) from the first connection until the device goes down, so its non-stall
 * interrupt, enabled when our event notifier is allowed, stays enabled: a fini/init cycle of the engine would leave
 * it masked (gk104_fifo_init rewrites the interrupt enables). */
static int gpu_dev_up(struct anv_device *adev)
{
	struct nvkm_device *device = &adev->npci.device;
	struct anv_gpu_dev *g = adev->gpu;
	struct nvkm_engine *fifo;

	if (g)
		return 0;
	if (!device->fifo)
		return 0;		/* no channels on this build: memory and VM calls still work */
	if (!(g = kzalloc(sizeof(*g), GFP_KERNEL)))
		return -ENOMEM;
	fifo = nvkm_engine_ref(&device->fifo->engine);
	if (IS_ERR(fifo)) {
		kfree(g);
		return PTR_ERR(fifo);
	}
	g->fifo = fifo;
	/* gr (3D and compute) is an nvkm engine: it is initialised on its first reference, which runs its one-time
	 * init and secure boot (ACR on the PMU loads the signed FECS/GPCCS images, then FECS starts). Taken here, with
	 * the first connection, so that the class list, GRAPH_UNITS and the GR runlist are known; a failure leaves the
	 * copy engines working and 3D/compute absent. device->gr exists only when the kext had the chip's firmware. */
	if (device->gr) {
		struct nvkm_engine *gr = nvkm_engine_ref(&device->gr->engine);
		if (IS_ERR(gr)) {
			g->gr_ret = PTR_ERR(gr);
			nvdev_error(device, "anv: gr did not come up (%d): no 3D or compute\n", g->gr_ret);
		} else {
			u64 units = nvkm_gr_units(device->gr);
			g->gr = gr;
			nvdev_info(device, "anv: gr up: %u GPCs, %u TPCs, %u ROPs\n", (u32)(units & 0xff),
				   (u32)((units >> 8) & 0xffff), (u32)(units >> 32));
		}
	}
	nvkm_event_ntfy_add(&device->fifo->nonstall.event, 0, NVKM_FIFO_NONSTALL_EVENT, false, nonstall_ntfy,
			    &g->nonstall);
	nvkm_event_ntfy_allow(&g->nonstall);
	g->nonstall_on = true;
	adev->gpu = g;
	return 0;
}

/* gr is up (referenced and initialised) for this device */
static struct nvkm_gr *gr_up(struct anv_device *adev)
{
	return adev->gpu && adev->gpu->gr ? adev->npci.device.gr : NULL;
}

void anv_gpu_teardown(struct anv_device *adev)
{
	struct anv_gpu_dev *g = adev->gpu;
	if (!g)
		return;
	if (g->nonstall_on)
		nvkm_event_ntfy_del(&g->nonstall);
	nvkm_engine_unref(&g->gr);
	nvkm_engine_unref(&g->fifo);
	kfree(g);
	adev->gpu = NULL;
}

/* ---- system sleep ----
 * As nouveau does around nvkm's device suspend (nvif_client_suspend/resume on each client): every connection's
 * client object tree is suspended, children first, so each channel is blocked, preempted and taken off its runlist
 * (uchan fini) and each NV_DEVICE object gives its device reference back; nothing is freed. The non-stall event is
 * blocked too: the fifo's init after the resume rewrites the interrupt enables, and only an allow that takes the
 * event from no users to one turns the non-stall interrupt on again (see gpu_dev_up). */
int anv_gpu_suspend(struct anv_device *adev)
{
	struct anv_gpu_conn *c, *done = NULL;
	struct anv_gpu_dev *g = adev->gpu;
	int ret = 0;

	if (g && g->nonstall_on)
		nvkm_event_ntfy_block(&g->nonstall);
	list_for_each_entry(c, &anv_gpu_conns, head) {
		if (c->adev != adev)
			continue;
		if ((ret = nvkm_object_fini(&c->client->object, NVKM_SUSPEND))) {
			nvdev_error(&adev->npci.device, "anv: GPU connection did not suspend (%d)\n", ret);
			done = c;
			break;
		}
	}
	if (!ret)
		return 0;
	/* the ones before it run again */
	list_for_each_entry(c, &anv_gpu_conns, head) {
		if (c == done)
			break;
		if (c->adev == adev)
			nvkm_object_init(&c->client->object);
	}
	if (g && g->nonstall_on)
		nvkm_event_ntfy_allow(&g->nonstall);
	return ret;
}

int anv_gpu_resume(struct anv_device *adev)
{
	struct anv_gpu_conn *c;
	struct anv_gpu_dev *g = adev->gpu;
	int failed = 0;

	if (g && g->nonstall_on)
		nvkm_event_ntfy_allow(&g->nonstall);
	list_for_each_entry(c, &anv_gpu_conns, head) {
		int ret;
		if (c->adev != adev)
			continue;
		if ((ret = nvkm_object_init(&c->client->object))) {
			nvdev_error(&adev->npci.device, "anv: GPU connection did not resume (%d)\n", ret);
			failed++;
		}
	}
	return failed;
}

int anv_gpu_ready(struct anv_device *adev)
{
	return adev && adev->inited && adev->npci.device.mmu && adev->npci.device.fb && adev->npci.device.fb->ram;
}

/* Whether the device-info table puts graphics on this runlist (also when gr is not built, as now). */
static bool gr_runlist(struct nvkm_device *device, int id)
{
	struct nvkm_top_device *tdev;
	if (!device->top)
		return false;
	list_for_each_entry(tdev, &device->top->device, head)
		if (tdev->type == NVKM_ENGINE_GR && tdev->runlist == id)
			return true;
	return false;
}

/* The runlist a channel of this kind goes on. Copy: a runlist of copy engines alone, preferring one graphics does not
 * share (an asynchronous CE; the GR runlist's own CE, GRCE, would timeslice with graphics), else any with one.
 * Graphics: the runlist whose engines include NVKM_ENGINE_GR, once gr is up (it needs NVIDIA's signed ACR/FECS/GPCCS
 * firmware, src/kext/firmware.h). Video: not built. */
static struct nvkm_runl *anv_gpu_runlist(struct anv_device *adev, u32 which)
{
	struct nvkm_device *device = &adev->npci.device;
	struct nvkm_fifo *fifo = device->fifo;
	struct nvkm_runl *runl, *any = NULL, *shared = NULL;
	struct nvkm_engn *engn;

	if (!fifo)
		return NULL;
	nvkm_runl_foreach(runl, fifo) {
		bool ce = false, other = false, gr = false;
		nvkm_runl_foreach_engn(engn, runl) {
			if (engn->engine->subdev.type == NVKM_ENGINE_CE)
				ce = true;
			else if (engn->engine->subdev.type == NVKM_ENGINE_GR)
				gr = true;
			else
				other = true;
		}
		if (which == AGPU_ENGINE_RUNLIST_GR && gr && gr_up(adev))
			return runl;
		if (which == AGPU_ENGINE_RUNLIST_CE && ce) {
			if (!gr && !other && !gr_runlist(device, runl->id))
				return runl;
			if (!gr && !other && !shared)
				shared = runl;
			if (!any)
				any = runl;
		}
	}
	if (which != AGPU_ENGINE_RUNLIST_CE)
		return NULL;
	return shared ? shared : any;
}

static bool has_ce(struct nvkm_device *device)
{
	for (int i = 0; i < ARRAY_SIZE(device->ce); i++)
		if (device->ce[i])
			return true;
	return false;
}

uint64_t anv_gpu_features(struct anv_device *adev)
{
	struct nvkm_device *device = &adev->npci.device;
	uint64_t f;

	if (!anv_gpu_ready(adev))
		return 0;
	/* SPARSE: gm200 page tables have sparse entries (vmmgm200.c). TILED: VM_BIND takes the PTE kind, validated by
	 * nvkm against the mmu's kind table. VRAM_USED: nvkm's RAM allocator. ASYNC_BIND is the user client's. */
	f = AGPU_FEATURE_SPARSE | AGPU_FEATURE_TILED | AGPU_FEATURE_VRAM_USED;
	/* channels and EXEC work where a copy runlist exists; graphics/compute classes appear with gr */
	if (device->fifo && has_ce(device) && anv_gpu_runlist(adev, AGPU_ENGINE_RUNLIST_CE))
		f |= AGPU_FEATURE_EXEC | AGPU_FEATURE_COPY_QUEUE;
	return f;
}

static u64 vram_used(struct nvkm_device *device)
{
	struct nvkm_ram *ram = device->fb->ram;
	struct nvkm_mm_node *node;
	u64 used = 0;

	mutex_lock(&ram->mutex);
	list_for_each_entry(node, &ram->vram.nodes, nl_entry) {
		if (node->type != NVKM_MM_TYPE_NONE && node->type != NVKM_MM_TYPE_HOLE)
			used += node->length;
	}
	mutex_unlock(&ram->mutex);
	return used << NVKM_RAM_MM_SHIFT;
}

static u64 bar1_size(struct nvkm_device *device)
{
	struct nvkm_vmm *bar1 = nvkm_bar_bar1_vmm(device);
	return bar1 ? bar1->limit - bar1->start : 0;
}

int anv_gpu_getparam(anv_gpu_conn *c, uint64_t param, uint64_t *v)
{
	struct nvkm_device *device = conn_device(c);
	mk_pci *pci = c->adev->desc.pci;

	switch (param) {
	case AGPU_PARAM_PCI_VENDOR: *v = mk_pci_read(pci, 0x00, 2); return AGPU_OK;
	case AGPU_PARAM_PCI_DEVICE: *v = mk_pci_read(pci, 0x02, 2); return AGPU_OK;
	case AGPU_PARAM_BUS_TYPE: *v = 2; return AGPU_OK;
	case AGPU_PARAM_FB_SIZE: *v = device->fb->ram->size; return AGPU_OK;
	case AGPU_PARAM_CHIPSET_ID: *v = device->chipset; return AGPU_OK;
	case AGPU_PARAM_GRAPH_UNITS:
		/* gr's counts from its one-time init (0x409604, the GPCs' TPC counts, ROPs), as nouveau gives them */
		if (!gr_up(c->adev))
			return AGPU_ENOSYS;
		*v = nvkm_gr_units(device->gr);
		return AGPU_OK;
	case AGPU_PARAM_PTIMER_TIME: *v = nvkm_timer_read(device->timer); return AGPU_OK;
	case AGPU_PARAM_VRAM_BAR_SIZE: *v = bar1_size(device); return AGPU_OK;
	case AGPU_PARAM_VRAM_USED: *v = vram_used(device); return AGPU_OK;
	case AGPU_PARAM_HAS_VMA_TILEMODE: *v = 1; return AGPU_OK;
	case AGPU_PARAM_VA_KERNEL_START: *v = 0x1000; return AGPU_OK;
	case AGPU_PARAM_VA_BITS: *v = ANV_GPU_VA_BITS; return AGPU_OK;
	case AGPU_PARAM_GPFIFO_ENTRIES: *v = ANV_GPU_GPFIFO_ENTRIES; return AGPU_OK;
	default: return AGPU_EINVAL;
	}
}

int anv_gpu_device_info(anv_gpu_conn *c, struct agpu_device_info *o)
{
	static const char hx[] = "0123456789abcdef";
	struct nvkm_device *device = conn_device(c);
	const struct anv_pci_desc *d = &c->adev->desc;
	const char *chip = device->chip ? device->chip->name : "GM20x";
	u32 k = 0, j;

	memset(o, 0, sizeof(*o));
	o->chipset = device->chipset;
	o->platform = AGPU_PLATFORM_DISCRETE;
	o->vendor_id = mk_pci_read(d->pci, 0x00, 2);
	o->device_id = mk_pci_read(d->pci, 0x02, 2);
	o->subsystem_vendor_id = mk_pci_read(d->pci, 0x2c, 2);
	o->subsystem_id = mk_pci_read(d->pci, 0x2e, 2);
	o->pci_domain = d->domain;
	o->pci_bus = d->bus;
	o->pci_dev = d->dev;
	o->pci_func = d->fn;
	o->revision = device->chiprev;
	o->vram_size = device->fb->ram->size;
	o->vram_bar_size = bar1_size(device);
	if (gr_up(c->adev)) {
		u64 units = nvkm_gr_units(device->gr);
		o->gpc_count = units & 0xff;
		o->tpc_count = (units >> 8) & 0xffff;
	}
	strscpy(o->chip, chip, sizeof(o->chip));
	/* never a guessed retail name: "NVIDIA <chip> (10de:xxxx)" */
	for (j = 0; "NVIDIA "[j]; j++)
		o->name[k++] = "NVIDIA "[j];
	for (j = 0; o->chip[j] && k < 40; j++)
		o->name[k++] = o->chip[j];
	o->name[k++] = ' ';
	o->name[k++] = '(';
	for (j = 0; j < 4; j++)
		o->name[k++] = hx[(o->vendor_id >> (12 - 4 * j)) & 15];
	o->name[k++] = ':';
	for (j = 0; j < 4; j++)
		o->name[k++] = hx[(o->device_id >> (12 - 4 * j)) & 15];
	o->name[k++] = ')';
	o->name[k] = 0;
	return AGPU_OK;
}

/* The engine classes user space may put on a channel, one per engine asked for. COPY: the CE engines' class. 3D,
 * COMPUTE, 2D, M2MF: once gr is up, the classes of gr's own table (gm200.c: FERMI_TWOD_A, KEPLER_INLINE_TO_MEMORY_B,
 * MAXWELL_B 0xb197, MAXWELL_COMPUTE_B 0xb1c0), by the kind their low byte names. */
int anv_gpu_class_list(anv_gpu_conn *c, uint32_t engines, uint32_t *out, uint32_t max, uint32_t *n)
{
	struct nvkm_device *device = conn_device(c);
	struct nvkm_gr *base = gr_up(c->adev);
	*n = 0;
	if ((engines & AGPU_ENGINE_COPY) && has_ce(device) && device->fifo && *n < max)
		out[(*n)++] = MAXWELL_DMA_COPY_A;
	if (base) {
		const struct gf100_gr *gr = gf100_gr(base);
		static const struct { u8 low; u32 engine; } kind[] = {
			{ 0x97, AGPU_ENGINE_3D }, { 0xc0, AGPU_ENGINE_COMPUTE }, { 0x2d, AGPU_ENGINE_2D },
			{ 0x40, AGPU_ENGINE_M2MF },
		};
		for (int i = 0; gr->func->sclass[i].oclass; i++)
			for (int k = 0; k < ARRAY_SIZE(kind); k++)
				if ((gr->func->sclass[i].oclass & 0xff) == kind[k].low && (engines & kind[k].engine) &&
				    *n < max)
					out[(*n)++] = gr->func->sclass[i].oclass;
	}
	return AGPU_OK;
}

int anv_gpu_zcull_info(anv_gpu_conn *c, struct agpu_zcull_info *out)
{
	(void)c; (void)out;
	return AGPU_ENOSYS;		/* gr's ZCULL geometry: with gr */
}

/* ---- connections ---- */
int anv_gpu_open(struct anv_device *adev, anv_gpu_conn **out)
{
	struct anv_gpu_conn *c;
	int ret;

	*out = NULL;
	if (!anv_gpu_ready(adev))
		return AGPU_ENODEV;
	if ((ret = gpu_dev_up(adev)))
		return to_agpu(ret);
	if (!(c = kzalloc(sizeof(*c), GFP_KERNEL)))
		return AGPU_ENOMEM;
	c->adev = adev;
	mutex_init(&c->mutex);
	INIT_LIST_HEAD(&c->maps);
	INIT_LIST_HEAD(&c->sparses);
	INIT_LIST_HEAD(&c->chans);
	if ((ret = nvkm_client_new("anv-gpu", adev->handle, NULL, NULL, client_event, &c->client))) {
		mutex_destroy(&c->mutex);
		kfree(c);
		return to_agpu(ret);
	}
	if ((ret = obj_new(c, 0, 0, NV_DEVICE, NULL, 0, &c->device_token))) {
		struct nvkm_object *object = &c->client->object;
		nvkm_object_fini(object, NVKM_POWEROFF);
		nvkm_object_del(&object);
		mutex_destroy(&c->mutex);
		kfree(c);
		return to_agpu(ret);
	}
	spin_lock(&anv_gpu_conns_lock);
	list_add_tail(&c->head, &anv_gpu_conns);
	spin_unlock(&anv_gpu_conns_lock);
	*out = c;
	return AGPU_OK;
}

static void map_drop(struct anv_gpu_conn *c, struct anv_gpu_map *m);

void anv_gpu_close(anv_gpu_conn *c)
{
	struct anv_gpu_chan *ch, *cht;
	struct anv_gpu_map *m, *mt;
	struct anv_gpu_sparse *s, *st;
	struct nvkm_object *object;

	if (!c)
		return;
	list_for_each_entry_safe(ch, cht, &c->chans, head)
		anv_gpu_chan_free(c, ch);
	mutex_lock(&c->mutex);
	list_for_each_entry_safe(m, mt, &c->maps, head)
		map_drop(c, m);
	list_for_each_entry_safe(s, st, &c->sparses, head) {
		nvkm_vmm_raw_sparse(c->vmm, s->va, s->size, false);
		list_del(&s->head);
		kfree(s);
	}
	mutex_unlock(&c->mutex);
	obj_del(c, &c->device_token);
	spin_lock(&anv_gpu_conns_lock);
	list_del(&c->head);
	spin_unlock(&anv_gpu_conns_lock);
	nvkm_vmm_unref(&c->vmm);
	object = &c->client->object;
	nvkm_object_fini(object, NVKM_POWEROFF);
	nvkm_object_del(&object);
	mutex_destroy(&c->mutex);
	kfree(c);
}

int anv_gpu_vm_init(anv_gpu_conn *c, uint64_t kaddr, uint64_t ksize)
{
	struct nvkm_mmu *mmu = conn_device(c)->mmu;
	struct nvkm_vmm *vmm = NULL;
	int ret;

	if (c->vmm)
		return AGPU_EINVAL;
	if ((kaddr | ksize) & 0xfff || ksize < ANV_GPU_KERNEL_VA_MIN || kaddr < 0x1000 ||
	    kaddr + ksize < kaddr || kaddr + ksize > (1ULL << ANV_GPU_VA_BITS))
		return AGPU_EINVAL;
	/* managed: the client owns everything outside [kaddr, kaddr + ksize), nvkm allocates inside it */
	ret = mmu->func->vmm.ctor(mmu, true, kaddr, ksize, NULL, 0, NULL, "anv-gpu", &vmm);
	if (ret) {
		nvkm_vmm_unref(&vmm);
		return to_agpu(ret);
	}
	vmm->managed.raw = true;
	mutex_lock(&c->mutex);
	spin_lock(&anv_gpu_conns_lock);
	c->vmm = vmm;
	spin_unlock(&anv_gpu_conns_lock);
	c->kaddr = kaddr;
	c->ksize = ksize;
	mutex_unlock(&c->mutex);
	return AGPU_OK;
}

/* ---- memory ---- */
int anv_gpu_bo_vram(anv_gpu_conn *c, uint64_t size, uint64_t align, uint32_t kind, int mappable, anv_gpu_bo **out)
{
	struct nvkm_device *device = conn_device(c);
	struct nvkm_mmu *mmu = device->mmu;
	struct gf100_mem_v0 args = { .version = 0, .contig = 0 };
	const u8 *kindm;
	struct anv_gpu_bo *bo;
	int type, kindn, ret;
	u8 kind_inv, page;

	*out = NULL;
	if (!size || size & 0xfff)
		return AGPU_EINVAL;
	kindm = mmu->func->kind(mmu, &kindn, &kind_inv);
	if (kind >= kindn || kindm[kind] == kind_inv)
		return AGPU_EINVAL;
	type = mmu_type(mmu, NVKM_MEM_VRAM | (mappable ? NVKM_MEM_MAPPABLE : 0), NVKM_MEM_UNCACHED);
	if (type < 0)
		return AGPU_ENODEV;
	if (!(bo = kzalloc(sizeof(*bo), GFP_KERNEL)))
		return AGPU_ENOMEM;
	/* 128 KiB pages when the size allows (big-page GPU mappings need them); physical alignment beyond the page size
	 * is not needed: GPU addresses come from VM_BIND, and nothing here uses compression tags */
	page = !(size & ((1ULL << 17) - 1)) ? 17 : 12;
	(void)align;
	ret = nvkm_mem_new_type(mmu, type, page, size, &args, sizeof(args), &bo->memory);
	if (ret) {
		kfree(bo);
		return ret == -ENOSPC || ret == -ENOMEM ? AGPU_ENOSPC : to_agpu(ret);
	}
	bo->adev = c->adev;
	bo->size = size;
	bo->vram = true;
	bo->kind = kindm[kind];		/* the uncompressed twin of a compressible kind */
	*out = bo;
	return AGPU_OK;
}

int anv_gpu_bo_pages(anv_gpu_conn *c, const uint64_t *phys, uint64_t npages, int cached, anv_gpu_bo **out)
{
	struct nvkm_mmu *mmu = conn_device(c)->mmu;
	struct nvif_mem_ram_v0 args = { .version = 0 };
	struct anv_gpu_bo *bo;
	int type, ret;
	u64 i;

	*out = NULL;
	if (!npages || npages > (1ULL << 28))
		return AGPU_EINVAL;
	type = cached ? mmu_type(mmu, NVKM_MEM_HOST | NVKM_MEM_COHERENT, NVKM_MEM_UNCACHED)
		      : mmu_type(mmu, NVKM_MEM_HOST | NVKM_MEM_UNCACHED, 0);
	if (type < 0)
		return AGPU_ENODEV;
	if (!(bo = kzalloc(sizeof(*bo), GFP_KERNEL)))
		return AGPU_ENOMEM;
	if (!(bo->dma = kvmalloc_array(npages, sizeof(*bo->dma), GFP_KERNEL))) {
		kfree(bo);
		return AGPU_ENOMEM;
	}
	for (i = 0; i < npages; i++) {
		if (phys[i] & 0xfff || !phys[i]) {
			kvfree(bo->dma);
			kfree(bo);
			return AGPU_EINVAL;
		}
		bo->dma[i] = phys[i];
	}
	bo->npages = npages;
	args.dma = bo->dma;
	ret = nvkm_mem_new_type(mmu, type, PAGE_SHIFT, npages << PAGE_SHIFT, &args, sizeof(args), &bo->memory);
	if (ret) {
		kvfree(bo->dma);
		kfree(bo);
		return to_agpu(ret);
	}
	bo->adev = c->adev;
	bo->size = npages << PAGE_SHIFT;
	*out = bo;
	return AGPU_OK;
}

/* A display surface's VRAM (anv_disp.c) as a BO, for the display's own copy channel (src/kext/flipcopy.cpp): the BO holds
 * a reference to the memory, so the VRAM is not handed out again while a mapping of it may still be written, even if
 * the display frees the surface first. Pitch-linear, kind 0. */
int anv_gpu_bo_surface(anv_gpu_conn *c, const struct anv_surface *s, anv_gpu_bo **out)
{
	struct anv_gpu_bo *bo;

	*out = NULL;
	if (!s || !s->size || s->size & 0xfff)
		return AGPU_EINVAL;
	if (!(bo = kzalloc(sizeof(*bo), GFP_KERNEL)))
		return AGPU_ENOMEM;
	if (!(bo->memory = anv_disp_surface_memory(s))) {
		kfree(bo);
		return AGPU_ENODEV;
	}
	bo->adev = c->adev;
	bo->size = s->size;
	bo->vram = true;
	bo->kind = 0;
	*out = bo;
	return AGPU_OK;
}

int anv_gpu_bo_bar1(anv_gpu_conn *c, anv_gpu_bo *bo, uint64_t *phys, uint64_t *size)
{
	struct nvkm_mmu *mmu = conn_device(c)->mmu;
	struct gf100_mem_map_v0 margs = { .version = 0, .ro = 0 };
	u64 addr, len;
	int ret;

	if (!bo->vram)
		return AGPU_EINVAL;
	if (!bo->bar1) {
		margs.kind = bo->kind;
		ret = mmu->func->mem.umap(mmu, bo->memory, &margs, sizeof(margs), &addr, &len, &bo->bar1);
		if (ret)
			return ret == -ENOSPC || ret == -ENOMEM ? AGPU_ENOSPC : to_agpu(ret);
		bo->bar1_phys = addr;
	}
	*phys = bo->bar1_phys;
	*size = bo->size;
	return AGPU_OK;
}

void anv_gpu_bo_free(anv_gpu_conn *c, anv_gpu_bo *bo)
{
	(void)c;
	if (!bo)
		return;
	if (bo->bar1)
		nvkm_vmm_put(nvkm_bar_bar1_vmm(&bo->adev->npci.device), &bo->bar1);
	nvkm_memory_unref(&bo->memory);
	if (bo->dma)
		kvfree(bo->dma);
	kfree(bo);
}

/* ---- the client's VA range ---- */
static bool in_user_range(struct anv_gpu_conn *c, u64 va, u64 size)
{
	return c->vmm && size && va + size > va && nvkm_vmm_in_managed_range(c->vmm, va, size);
}

/* the largest page size the memory, its target and the alignment of va, size and offset allow */
static int pick_page(struct anv_gpu_conn *c, struct anv_gpu_bo *bo, u64 va, u64 size, u64 offset)
{
	const struct nvkm_vmm_page *page = c->vmm->func->page;
	u8 need = bo->vram ? NVKM_VMM_PAGE_VRAM : NVKM_VMM_PAGE_HOST;
	u8 mem = nvkm_memory_page(bo->memory);
	int i;

	for (i = 0; page[i].shift; i++) {
		u64 m = (1ULL << page[i].shift) - 1;
		if (!(page[i].type & need) || page[i].shift > mem || ((va | size | offset) & m))
			continue;
		return i;
	}
	return -EINVAL;
}

static bool overlaps(u64 a, u64 as, u64 b, u64 bs) { return a < b + bs && b < a + as; }

int anv_gpu_map(anv_gpu_conn *c, anv_gpu_bo *bo, uint64_t offset, uint64_t va, uint64_t size, uint32_t kind)
{
	struct gf100_vmm_map_v0 args = { .version = 0, .vol = !bo->vram, .ro = 0, .priv = 0, .kind = (u8)kind };
	struct nvkm_vma vma = {
		.addr = va,
		.size = size,
		.used = true,
		.mapref = false,
		.no_comp = true,
	};
	struct anv_gpu_map *m, *o;
	int refd, ret;

	if (!c->vmm)
		return AGPU_ENOTREADY;
	if (!in_user_range(c, va, size) || kind > 0xff || offset + size > bo->size || offset + size < offset)
		return AGPU_EINVAL;
	mutex_lock(&c->mutex);
	list_for_each_entry(o, &c->maps, head) {
		if (overlaps(o->va, o->size, va, size)) {
			mutex_unlock(&c->mutex);
			return AGPU_EEXIST;
		}
	}
	refd = pick_page(c, bo, va, size, offset);
	if (refd < 0 || !(m = kzalloc(sizeof(*m), GFP_KERNEL))) {
		mutex_unlock(&c->mutex);
		return refd < 0 ? AGPU_EINVAL : AGPU_ENOMEM;
	}
	ret = nvkm_vmm_raw_get(c->vmm, va, size, refd);
	if (ret == 0) {
		vma.page = vma.refd = refd;
		ret = nvkm_memory_map(bo->memory, offset, c->vmm, &vma, &args, sizeof(args));
		nvkm_memory_unref(&vma.memory);
		if (ret)
			nvkm_vmm_raw_put(c->vmm, va, size, refd);
	}
	if (ret) {
		mutex_unlock(&c->mutex);
		kfree(m);
		return to_agpu(ret);
	}
	m->va = va;
	m->size = size;
	m->refd = refd;
	m->bo = bo;
	list_add_tail(&m->head, &c->maps);
	mutex_unlock(&c->mutex);
	return AGPU_OK;
}

/* Unmap m: the parts inside sparse ranges go back to sparse entries, the rest to invalid ones; then the page tables
 * referenced for it are released. Called with c->mutex held. */
static void map_drop(struct anv_gpu_conn *c, struct anv_gpu_map *m)
{
	u64 va = m->va, end = m->va + m->size;

	while (va < end) {
		struct anv_gpu_sparse *s, *in = NULL;
		u64 next = end;
		list_for_each_entry(s, &c->sparses, head) {
			if (va >= s->va && va < s->va + s->size)
				in = s;
			else if (s->va > va && s->va < next)
				next = s->va;
		}
		if (in && in->va + in->size < next)
			next = in->va + in->size;
		if (next > end)
			next = end;
		nvkm_vmm_raw_unmap(c->vmm, va, next - va, in != NULL, m->refd);
		va = next;
	}
	nvkm_vmm_raw_put(c->vmm, m->va, m->size, m->refd);
	list_del(&m->head);
	kfree(m);
}

int anv_gpu_unmap(anv_gpu_conn *c, uint64_t va, uint64_t size)
{
	struct anv_gpu_map *m;

	if (!c->vmm)
		return AGPU_ENOTREADY;
	mutex_lock(&c->mutex);
	list_for_each_entry(m, &c->maps, head) {
		if (m->va == va && m->size == size) {
			map_drop(c, m);
			mutex_unlock(&c->mutex);
			return AGPU_OK;
		}
	}
	mutex_unlock(&c->mutex);
	return AGPU_EINVAL;
}

int anv_gpu_sparse(anv_gpu_conn *c, uint64_t va, uint64_t size, int on)
{
	struct anv_gpu_sparse *s;
	int ret;

	if (!c->vmm)
		return AGPU_ENOTREADY;
	if (!in_user_range(c, va, size) || (va | size) & 0xfff)
		return AGPU_EINVAL;
	mutex_lock(&c->mutex);
	list_for_each_entry(s, &c->sparses, head) {
		if (on && overlaps(s->va, s->size, va, size)) {
			mutex_unlock(&c->mutex);
			return AGPU_EEXIST;
		}
		if (!on && s->va == va && s->size == size) {
			nvkm_vmm_raw_sparse(c->vmm, va, size, false);
			list_del(&s->head);
			kfree(s);
			mutex_unlock(&c->mutex);
			return AGPU_OK;
		}
	}
	if (!on) {
		mutex_unlock(&c->mutex);
		return AGPU_EINVAL;
	}
	if (!(s = kzalloc(sizeof(*s), GFP_KERNEL))) {
		mutex_unlock(&c->mutex);
		return AGPU_ENOMEM;
	}
	ret = nvkm_vmm_raw_sparse(c->vmm, va, size, true);
	if (ret) {
		mutex_unlock(&c->mutex);
		kfree(s);
		return to_agpu(ret);
	}
	s->va = va;
	s->size = size;
	list_add_tail(&s->head, &c->sparses);
	mutex_unlock(&c->mutex);
	return AGPU_OK;
}

/* ---- channels ---- */
static u32 mthd(u32 subc, u32 method, u32 count)
{
	return NVDEF(NV906F, DMA, SEC_OP, INC_METHOD) | NVVAL(NV906F, DMA, METHOD_COUNT, count) |
	       NVVAL(NV906F, DMA, METHOD_SUBCHANNEL, subc) | NVVAL(NV906F, DMA, METHOD_ADDRESS, method >> 2);
}

static u32 userd_rd(struct anv_gpu_chan *ch, u32 off)
{
	struct nvkm_chan *chan = ch->chan;
	u32 v;
	nvkm_kmap(chan->userd.mem);
	v = nvkm_ro32(chan->userd.mem, chan->userd.base + off);
	nvkm_done(chan->userd.mem);
	return v;
}

static void userd_wr(struct anv_gpu_chan *ch, u32 off, u32 v)
{
	struct nvkm_chan *chan = ch->chan;
	nvkm_kmap(chan->userd.mem);
	nvkm_wo32(chan->userd.mem, chan->userd.base + off, v);
	nvkm_done(chan->userd.mem);
}

static int killed_ntfy(struct nvkm_event_ntfy *ntfy, u32 bits)
{
	struct anv_gpu_chan *ch = container_of(ntfy, struct anv_gpu_chan, killed);
	void (*fn)(void) = READ_ONCE(anv_gpu_notify_fn);
	atomic_set(&ch->dead, 1);
	if (fn)
		fn();
	return NVKM_EVENT_KEEP;
}

int anv_gpu_chan_alloc(anv_gpu_conn *c, uint32_t runlist, const uint32_t *classes, const uint32_t *subch,
		       uint32_t n, anv_gpu_chan **out)
{
	static const char name[] = "anv-gpu";
	struct nvkm_device *device = conn_device(c);
	struct nvkm_mmu *mmu = device->mmu;
	struct {
		struct nvif_chan_v0 v0;
		char name[sizeof(name)];
	} args = {};
	struct nvkm_runl *runl;
	struct nvkm_object *object;
	struct anv_gpu_chan *ch;
	u32 i, *pro;
	int type, ret;

	*out = NULL;
	if (!c->vmm)
		return AGPU_ENOTREADY;
	if (n > 8)
		return AGPU_EINVAL;
	if (runlist != AGPU_ENGINE_RUNLIST_GR && runlist != AGPU_ENGINE_RUNLIST_CE &&
	    runlist != AGPU_ENGINE_RUNLIST_NVDEC)
		return AGPU_EINVAL;
	if (!(anv_gpu_features(c->adev) & AGPU_FEATURE_EXEC) || !(runl = anv_gpu_runlist(c->adev, runlist)))
		return AGPU_ENOSYS;
	type = mmu_type(mmu, NVKM_MEM_HOST | NVKM_MEM_COHERENT | NVKM_MEM_MAPPABLE, NVKM_MEM_UNCACHED);
	if (type < 0)
		return AGPU_ENODEV;
	if (!(ch = kzalloc(sizeof(*ch), GFP_KERNEL)))
		return AGPU_ENOMEM;
	ch->c = c;
	INIT_LIST_HEAD(&ch->head);

	/* the block: completion value, GPFIFO, prologue and kernel pushes, in system memory, in the kernel VA range */
	if ((ret = nvkm_mem_new_type(mmu, type, PAGE_SHIFT, CHAN_BLOCK, NULL, 0, &ch->mem)) ||
	    (ret = nvkm_mem_map_host(ch->mem, (void **)&ch->cpu)))
		goto fail;
	memset(ch->cpu, 0, CHAN_BLOCK);
	if ((ret = nvkm_vmm_get(c->vmm, 12, CHAN_BLOCK, &ch->vma)))
		goto fail;
	if ((ret = nvkm_memory_map(ch->mem, 0, c->vmm, ch->vma, NULL, 0)))
		goto fail;
	ch->gpu = ch->vma->addr;

	args.v0.version = 0;
	args.v0.namelen = sizeof(name);
	args.v0.runlist = runl->id;
	args.v0.runq = 0;
	args.v0.priv = 0;
	args.v0.devm = BIT(0);
	args.v0.vmm = VMM_HANDLE;
	args.v0.offset = ch->gpu + CHAN_GPFIFO;
	args.v0.length = ANV_GPU_GPFIFO_ENTRIES * 8;
	memcpy(args.name, name, sizeof(name));
	if ((ret = obj_new(c, c->device_token, 0, MAXWELL_CHANNEL_GPFIFO_A, &args, sizeof(args), &ch->token)))
		goto fail;
	object = nvkm_object_search(c->client, ch->token, NULL);
	if (IS_ERR(object) || !(ch->chan = nvkm_uchan_chan(object))) {
		ret = -ENODEV;
		goto fail;
	}
	nvkm_event_ntfy_add(&ch->chan->cgrp->runl->chid->event, ch->chan->id, NVKM_CHAN_EVENT_ERRORED, false,
			    killed_ntfy, &ch->killed);
	nvkm_event_ntfy_allow(&ch->killed);

	/* engine objects, and the prologue that binds them to their subchannels (SET_OBJECT takes the class) */
	pro = (u32 *)(ch->cpu + CHAN_PROLOGUE);
	for (i = 0; i < n; i++) {
		if ((ret = obj_new(c, ch->token, classes[i], classes[i], NULL, 0, &ch->obj[i])))
			goto fail;
		ch->nobj = i + 1;
		if (subch[i] > 7)
			continue;
		pro[ch->prologue_dwords++] = mthd(subch[i], SET_OBJECT, 1);
		pro[ch->prologue_dwords++] = classes[i] & 0xffff;
	}
	ch->put = userd_rd(ch, USERD_GP_PUT) % ANV_GPU_GPFIFO_ENTRIES;
	mutex_lock(&c->mutex);
	list_add_tail(&ch->head, &c->chans);
	mutex_unlock(&c->mutex);
	*out = ch;
	return AGPU_OK;

fail:
	anv_gpu_chan_free(c, ch);
	if (ret == -EINVAL)
		return AGPU_EINVAL;		/* a class this runlist has no engine for */
	return to_agpu(ret);
}

void anv_gpu_chan_free(anv_gpu_conn *c, anv_gpu_chan *ch)
{
	if (!ch)
		return;
	mutex_lock(&c->mutex);
	list_del_init(&ch->head);
	mutex_unlock(&c->mutex);
	if (ch->killed.event)
		nvkm_event_ntfy_del(&ch->killed);
	while (ch->nobj)
		obj_del(c, &ch->obj[--ch->nobj]);
	obj_del(c, &ch->token);		/* removes it from the runlist, preempted, and frees nvkm's channel */
	ch->chan = NULL;
	if (ch->vma)
		nvkm_vmm_put(c->vmm, &ch->vma);
	if (ch->cpu)
		vunmap(ch->cpu);
	nvkm_memory_unref(&ch->mem);
	kfree(ch);
}

static u32 gp_get(struct anv_gpu_chan *ch) { return userd_rd(ch, USERD_GP_GET) % ANV_GPU_GPFIFO_ENTRIES; }

/* the 32-bit release widened against the last value pushed (never 2^31 submissions outstanding: the ring is 1024) */
uint64_t anv_gpu_chan_completed(anv_gpu_chan *ch)
{
	u64 v = (ch->seq & ~0xffffffffULL) | READ_ONCE(*(volatile u32 *)(ch->cpu + CHAN_SEM));
	if (v > ch->seq)
		v -= 1ULL << 32;
	return v;
}

uint32_t anv_gpu_chan_room(anv_gpu_chan *ch)
{
	u32 used = (ch->put + ANV_GPU_GPFIFO_ENTRIES - gp_get(ch)) % ANV_GPU_GPFIFO_ENTRIES;
	if (ch->seq - anv_gpu_chan_completed(ch) >= SLOTS - 1)
		return 0;
	return ANV_GPU_GPFIFO_ENTRIES - 1 - used;
}

void anv_gpu_chan_kill(anv_gpu_chan *ch)
{
	/* as nvkm does for a channel it recovers: errored (uchan init leaves it off its runlist), blocked, preempted */
	if (ch->chan && !atomic_read(&ch->chan->errored))
		nvkm_chan_error(ch->chan, true);
	atomic_set(&ch->dead, 1);
}

int anv_gpu_chan_error(anv_gpu_chan *ch)
{
	if (!atomic_read(&ch->dead) && ch->chan && atomic_read(&ch->chan->errored))
		atomic_set(&ch->dead, 1);
	return atomic_read(&ch->dead);
}

static void gp_entry(struct anv_gpu_chan *ch, u64 va, u32 bytes, bool sync)
{
	volatile u32 *e = (volatile u32 *)(ch->cpu + CHAN_GPFIFO + ch->put * 8);
	e[0] = lower_32_bits(va) & ~3u;
	e[1] = GP_ENTRY1_GET_HI(va) | GP_ENTRY1_LENGTH(bytes / 4) | (sync ? GP_ENTRY1_SYNC_WAIT : 0);
	ch->put = (ch->put + 1) % ANV_GPU_GPFIFO_ENTRIES;
}

int anv_gpu_chan_push(anv_gpu_chan *ch, const struct agpu_exec_push *p, uint32_t n, uint64_t *seq)
{
	u64 s = ch->seq + 1, sem = ch->gpu + CHAN_SEM;
	u32 slot = (u32)(s % SLOTS), *k = (u32 *)(ch->cpu + CHAN_SLOTS + slot * SLOT_SIZE), i, w = 0;

	if (anv_gpu_chan_error(ch))
		return AGPU_ENODEV;
	for (i = 0; i < n; i++)
		if ((p[i].va | p[i].va_len) & 3 || !p[i].va_len || p[i].va_len / 4 > GP_LENGTH_MAX ||
		    p[i].va >> ANV_GPU_VA_BITS)
			return AGPU_EINVAL;
	if (!ch->prologue_done && ch->prologue_dwords)
		gp_entry(ch, ch->gpu + CHAN_PROLOGUE, ch->prologue_dwords * 4, false);
	ch->prologue_done = true;
	for (i = 0; i < n; i++)
		gp_entry(ch, p[i].va, p[i].va_len, p[i].flags & AGPU_EXEC_PUSH_NO_PREFETCH);
	/* the kernel's push: release s (4 bytes) when the work before it is done (WFI), then a non-stall interrupt */
	k[w++] = mthd(0, NV906F_SEMAPHOREA, 4);
	k[w++] = NVVAL(NV906F, SEMAPHOREA, OFFSET_UPPER, upper_32_bits(sem) & 0xff);
	k[w++] = lower_32_bits(sem) & ~3u;
	k[w++] = (u32)s;
	k[w++] = NVDEF(NV906F, SEMAPHORED, OPERATION, RELEASE) | NVDEF(NV906F, SEMAPHORED, RELEASE_WFI, EN) |
		 NVDEF(NV906F, SEMAPHORED, RELEASE_SIZE, 4BYTE);
	k[w++] = mthd(0, NV906F_NON_STALL_INTERRUPT, 1);
	k[w++] = 0;
	gp_entry(ch, ch->gpu + CHAN_SLOTS + slot * SLOT_SIZE, w * 4, false);
	wmb();
	userd_wr(ch, USERD_GP_PUT, ch->put);
	ch->seq = s;
	*seq = s;
	return AGPU_OK;
}

void anv_gpu_set_notify(struct anv_device *adev, void (*fn)(void))
{
	(void)adev;
	WRITE_ONCE(anv_gpu_notify_fn, fn);
}

/* ---- for the host tests ---- */
int anv_gpu_debug_chan(anv_gpu_chan *ch, struct anv_gpu_chan_debug *o)
{
	memset(o, 0, sizeof(*o));
	if (!ch->chan)
		return -ENODEV;
	o->chid = ch->chan->id;
	o->inst = ch->chan->inst->addr;
	o->gpfifo = (u32 *)(ch->cpu + CHAN_GPFIFO);
	o->gpfifo_va = ch->gpu + CHAN_GPFIFO;
	o->block = ch->cpu;
	o->block_va = ch->gpu;
	o->block_size = CHAN_BLOCK;
	o->sem_va = ch->gpu + CHAN_SEM;
	o->gp_put = userd_rd(ch, USERD_GP_PUT);
	o->gp_get = userd_rd(ch, USERD_GP_GET);
	return 0;
}

void anv_gpu_debug_set_gp_get(anv_gpu_chan *ch, uint32_t get) { userd_wr(ch, USERD_GP_GET, get); }

/* Walk a two-level layout (a directory over leaf tables) the way the vmm's descriptors describe it. For each page size
 * from the smallest up: the directory entry, its child table, the half for that level (small pages in pt[1], large
 * in pt[0]), the entry. A valid entry wins; else a non-zero one (sparse); else the first one found. 1: the directory
 * entry itself is sparse (no table below it), *pte is that entry. */
static u64 ro64(struct nvkm_memory *memory, u64 off)
{
	u64 v;
	nvkm_kmap(memory);
	v = nvkm_ro32(memory, off) | (u64)nvkm_ro32(memory, off + 4) << 32;
	nvkm_done(memory);
	return v;
}

static int pte_walk(struct nvkm_vmm *vmm, u64 va, u64 *pte, int *shift)
{
	const struct nvkm_vmm_page *page = vmm->func->page;
	int i, last = -1, ret = -ENOENT;

	for (i = 0; page[i].shift; i++)
		last = i;
	for (i = last; i >= 0; i--) {
		const struct nvkm_vmm_desc *desc = page[i].desc;
		struct nvkm_vmm_pt *pgt;
		struct nvkm_mmu_pt *pt;
		u32 pdei, ptei;
		u64 v;

		if (!desc[1].bits || desc[2].bits)
			continue;		/* only directory + leaf layouts (GM20x) */
		pdei = (va >> (page[i].shift + desc[0].bits)) & ((1u << desc[1].bits) - 1);
		ptei = (va >> page[i].shift) & ((1u << desc[0].bits) - 1);
		pgt = vmm->pd->pde ? vmm->pd->pde[pdei] : NULL;
		if (NVKM_VMM_PDE_SPARSED(pgt)) {
			pt = vmm->pd->pt[0];
			*pte = ro64(pt->memory, pt->base + pdei * desc[1].size);
			*shift = page[i].shift + desc[0].bits;
			return 1;
		}
		if (!pgt || !(pt = pgt->pt[desc[0].type == SPT]))
			continue;
		v = ro64(pt->memory, pt->base + ptei * desc[0].size);
		if ((v & 1) || ret < 0 || (v && !*pte)) {
			*pte = v;
			*shift = page[i].shift;
			ret = 0;
			if (v & 1)
				break;
		}
	}
	return ret;
}

int anv_gpu_debug_pte(anv_gpu_conn *c, uint64_t va, uint64_t *pte, int *shift)
{
	u64 v = 0;
	int ret;
	if (!c->vmm)
		return -ENODEV;
	mutex_lock(&c->vmm->mutex.vmm);
	ret = pte_walk(c->vmm, va, &v, shift);
	mutex_unlock(&c->vmm->mutex.vmm);
	*pte = v;
	return ret;
}

int anv_gpu_debug_bar1_pte(struct anv_device *adev, uint64_t off, uint64_t *pte, int *shift)
{
	struct nvkm_vmm *bar1 = nvkm_bar_bar1_vmm(&adev->npci.device);
	u64 v = 0;
	int ret;
	if (!bar1)
		return -ENODEV;
	mutex_lock(&bar1->mutex.vmm);
	ret = pte_walk(bar1, bar1->start + off, &v, shift);
	mutex_unlock(&bar1->mutex.vmm);
	*pte = v;
	return ret;
}

uint64_t anv_gpu_debug_bo_vram(anv_gpu_bo *bo) { return bo->vram ? nvkm_memory_addr(bo->memory) : 0; }
