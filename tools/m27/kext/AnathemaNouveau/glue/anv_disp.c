/* SPDX-License-Identifier: MIT */
/*
 * anv_disp.c: the display half of the kext interface (anv_disp.h) on nvkm, for GM20x (nvkm gm200_disp).
 *
 * Our own mode-set client, written against nvkm's display objects and the MIT EVO class headers in
 * include/nvhw/class. Nothing here comes from nouveau's DRM side. The pieces:
 *
 *   Objects. One nvkm client ("anv-disp") on the device, talking to nvkm through nvkm_ioctl exactly as an nvif
 *   client would (struct nvif_ioctl_v0 packets): a device object (NV_DEVICE), the display object (GM200_DISP,
 *   which runs the display engine's one-time init on first use), one outp object per DCB output, the core channel
 *   (GM200_DISP_CORE_CHANNEL_DMA) and one base channel per lit head (GK110_DISP_BASE_CHANNEL_DMA), each with two
 *   context DMAs (NV_DMA_IN_MEMORY, VRAM): all of VRAM for scan-out ("ISO") and its 4 KiB notifier. Events come
 *   straight from nvkm's event sources (nvkm_event_ntfy_add): channel "awaken" (disp->uevent), head vblank
 *   (disp->vblank) and HPD GPIO lines (gpio->event).
 *
 *   Push buffers. nvkm's DMA channels take their push buffer as a client memory handle (nv50_disp_dmac_push ->
 *   nvkm_umem_search). Rather than building the user memory class (mmu/umem.c, which needs the unlicensed umem.h
 *   and the NVIF mmu/mem interface), the display client owns its memory directly: each push buffer is one 4 KiB
 *   page of coherent system memory from nvkm_mem_new_type (target HOST, so the engine fetches it over PCIe and
 *   the CPU writes it through an ordinary mapping), registered under a token in a small table that our
 *   nvkm_umem_search (below) answers from. The push buffer is a 4 KiB ring (PUT/GET are byte offsets, bits 11:2),
 *   wrapped with a JUMP to 0 once the engine has caught up.
 *
 *   Methods. Encoded with the class headers' field macros (nvhw/drf.h NVVAL/NVDEF): 907d/917d for the core channel
 *   (heads at 0x300 stride, SORs at 0x20), 907c for the base channel; the channel-global methods both inherit from
 *   the 507d/507c classes (UPDATE 0x80, core SET_NOTIFIER_CONTROL 0x84 / SET_CONTEXT_DMA_NOTIFIER 0x88, base
 *   SET_NOTIFIER_CONTROL 0xa0 / SET_CONTEXT_DMA_NOTIFIER 0xa4), which nvkm's gf119 method lists confirm for the
 *   GF119+ channels (gf119_disp_core_mthd_base, gf119_disp_base_mthd_base).
 *
 *   Completion. Every UPDATE we send asks for its notifier in "write + awaken" mode: the engine writes the
 *   notifier and raises the channel's awaken interrupt. A wait ends on whichever is seen first (the awaken event
 *   count moving, or the notifier word: core COMPLETION_0.DONE, base STATUS = FINISHED).
 *
 *   Mode set (GM20x, linear 32-bit surfaces, one plane per head, no scaling): acquire the output's SOR through
 *   nvkm (NVIF_OUTP_V0_ACQUIRE), train DP links through nvkm (DPCD capabilities over AUX, NVIF_OUTP_V0_DP_RATES,
 *   NVIF_OUTP_V0_DP_TRAIN), then one core update: SOR owner/protocol, head raster, pixel clock, output resource,
 *   viewport, usage bounds and the surface (so the head scans out even before the base channel has run), wait;
 *   then the same surface on the base channel, wait. nvkm's supervisor interrupts do the rest (pixel clock PLL,
 *   SOR clocks, DP watermarks). Any failure turns the head off again and releases the SOR.
 *
 *   HDMI (anv_cta.h for what the EDID says and the packets): a TMDS sink whose EDID has the HDMI VSDB is driven in
 *   HDMI mode, else as DVI (165 MHz, no InfoFrame, no audio). In HDMI mode, after the SOR is acquired and before the
 *   core update: SCDC over the DDC bus when the sink has it (Source_Version 1; TMDS_Config scrambling and the 1/40
 *   clock ratio above 340 MHz, both off below), nvkm's HDMI control (NVIF_OUTP_V0_HDMI: HDMI_CTRL with the audio/control
 *   packet budget of the horizontal blank, gm200's SOR scrambling bits and its TMDS clock divider for the supervisor),
 *   the AVI InfoFrame and, for the HDMI 1.4b 4K formats to an HDMI 1.4 sink, the HDMI VSI (NVIF_OUTP_V0_INFOFRAME). A
 *   CE format to a sink that cannot take full range (no QS) gets limited-range RGB: the head's output LUT compresses to
 *   16-235. Audio (HDMI and DP sinks with audio): the SOR is acquired with HDA, and once the head is lit nvkm gets the
 *   ELD (NVIF_OUTP_V0_HDA_ELD: gf119 HDA pin present + ELD valid, DP audio enabled); turning the head off takes the ELD
 *   back first (pin not present), then HDMI off.
 *
 *   Raster timing convention (our own reading of the hardware's raster model, from how nvkm's gf119_head_state and
 *   nv50_disp_super_2_2_dp use the values): the raster origin is the start of horizontal/vertical sync, ends are
 *   inclusive: SYNC_END = sync width - 1, BLANK_END = total - sync start - 1, BLANK_START = BLANK_END + active.
 */
#include <core/client.h>
#include <core/ioctl.h>
#include <core/memory.h>
#include <core/event.h>
#include <subdev/bar.h>
#include <subdev/fb.h>
#include <subdev/gpio.h>
#include <subdev/i2c.h>
#include <subdev/mmu.h>
#include <subdev/mmu/mem.h>
#include <engine/disp.h>
#include <engine/disp/chan.h>
#include <engine/disp/conn.h>
#include <engine/disp/head.h>
#include <engine/disp/ior.h>
#include <engine/disp/outp.h>
#include <linux/i2c.h>
#include <nvif/class.h>
#include <nvif/ioctl.h>
#include <nvif/cl0002.h>
#include <nvif/if0010.h>
#include <nvif/if0012.h>
#include <nvif/if0014.h>
#include <nvif/if900b.h>
#include <nvhw/drf.h>
#include <nvhw/class/cl507a.h>
#include <nvhw/class/cl507c.h>
#include <nvhw/class/cl507d.h>
#include <nvhw/class/cl907c.h>
#include <nvhw/class/cl907d.h>
#include <nvhw/class/cl917d.h>
#include "anv_priv.h"
#include "anv_cta.h"

#define ANV_HEADS		4
#define ANV_OUTPS		16
#define ANV_PUSH_SIZE		0x1000
#define ANV_HANDLE_ISO		0xf0000001	/* context DMA handles, bound per channel */
#define ANV_HANDLE_NTFY		0xf0000002
#define ANV_WAIT_MS		1000		/* GET catching up, an update completing */

struct anv_chan {
	u64 token;			/* the channel object in our client */
	u64 push_token;			/* its push buffer in the umem table */
	int chid;			/* nvkm's chid.user: user area, interrupt bit, event index */
	u32 user;			/* BAR0 offset of the user area: PUT at +0, GET at +4 */
	struct nvkm_memory *push;
	u32 *pb;
	u32 put, cur;			/* bytes: what the engine was given, where the next method goes */
	struct nvkm_memory *ntfy;	/* 4 KiB of VRAM */
	struct nvkm_event_ntfy awaken;
	atomic_t awakens;
	bool live;
};

/* display-owned VRAM the CPU fills through BAR1 (LUTs, cursor images) */
struct anv_vbuf {
	struct nvkm_memory *memory;
	struct nvkm_vma *vma;
	void __iomem *map;
	u64 addr, size;
};

struct anv_disp_surf {
	struct list_head head;
	struct nvkm_memory *memory;
	struct nvkm_vma *vma;
	void __iomem *map;
	bool dead;			/* the device went away under it */
};

struct anv_outp {
	bool present;
	u64 token;
	struct nvkm_outp *outp;
	struct anv_output info;
	u8 proto;			/* NVIF_OUTP_V0_PROTO_* */
	u8 dpcd[DP_RECEIVER_CAP_SIZE];
	bool dpcd_valid;
	int head;			/* lit on this head, -1 none */
	int or, link;
	struct anv_cta_sink sink;	/* what its last EDID said (anv_disp_edid), zero: unknown */
	bool hda;			/* the SOR was acquired with HDA */
	bool audio;			/* nvkm has its ELD (the HDA pin is present) */
	bool hdmi_on;			/* HDMI mode: nvkm's HDMI control on */
	bool scrambled;			/* the sink was told to descramble (SCDC TMDS_Config) */
};

struct anv_head {
	struct anv_disp *d;
	int id;
	bool present, lit;
	int output;
	struct anv_mode mode;
	struct anv_surface surf;	/* what it shows */
	struct anv_chan base;
	u64 flip_seq, flip_done;
	u32 flip_awakens;		/* awaken count when the pending flip was sent */
	bool vblank_on, vblank_added;
	struct nvkm_event_ntfy vblank;
	/* output LUT: two buffers (the engine reads lut[lut_live] while the other is filled); the table survives mode
	 * sets and a rebuilt client (gamma: 3 x 1024 16-bit values, NULL identity) */
	struct anv_vbuf lut[2];
	int lut_live;
	u16 *gamma;
	bool limited;			/* limited-range RGB (16-235): the LUT compresses */
	/* hardware cursor: two images in VRAM the same way, a CPU copy for a rebuilt client, the cursor channel */
	struct anv_vbuf curs[2];
	int curs_live;
	u32 *curs_img;			/* curs_size x curs_size A8R8G8B8 */
	u32 curs_size;			/* 32, 64, 128, 256; 0: no image */
	bool curs_premult;
	bool curs_visible;		/* asked for (shown once there is an image) */
	bool curs_shown;		/* what the last core update said */
	s32 curs_x, curs_y;
	u64 curs_token;			/* GK104_DISP_CURSOR object */
	u32 curs_user;			/* BAR0 offset of its PIO area */
	bool curs_chan;
};

struct anv_disp {
	struct anv_device *adev;
	struct mutex mutex;
	bool live;			/* the client and its objects exist */
	struct nvkm_client *client;
	u64 next_token;
	u64 device_token, disp_token;
	u32 head_mask, outp_mask, conn_mask;
	struct anv_head head[ANV_HEADS];
	struct anv_outp outp[ANV_OUTPS];
	struct anv_chan core;
	struct list_head surfs;

	anv_vblank_fn *vblank_fn;
	anv_hotplug_fn *hotplug_fn;
	void *cb_arg;
	struct anv_hpd {
		struct nvkm_event_ntfy ntfy;
		struct anv_disp *d;
		int conn;
	} hpd[ANV_OUTPS];			/* per connector with an HPD GPIO line */
	struct work_struct hotplug_work;
	atomic_t hotplug_pending;		/* bit n: connector n changed */
};

/* ---- the client's memory table (nvkm_umem_search) ---- */
struct anv_umem {
	struct list_head head;
	struct nvkm_client *client;
	u64 token;
	struct nvkm_memory *memory;
};
static LIST_HEAD(anv_umems);
static DEFINE_SPINLOCK(anv_umem_lock);

/* nv50_disp_dmac_push looks the push buffer up by the handle given at channel creation. nvkm's own umem.c is not
 * built (see the file header); this answers from the memory the display client registered. The caller owns the
 * returned reference (nvkm_disp_chan_dtor drops it). */
struct nvkm_memory *nvkm_umem_search(struct nvkm_client *client, u64 handle)
{
	struct nvkm_memory *memory = NULL;
	struct anv_umem *u;

	spin_lock(&anv_umem_lock);
	list_for_each_entry(u, &anv_umems, head) {
		if (u->client == client && u->token == handle) {
			memory = nvkm_memory_ref(u->memory);
			break;
		}
	}
	spin_unlock(&anv_umem_lock);
	return memory ? memory : ERR_PTR(-ENOENT);
}

static int umem_add(struct nvkm_client *client, u64 token, struct nvkm_memory *memory)
{
	struct anv_umem *u = kzalloc(sizeof(*u), GFP_KERNEL);
	if (!u)
		return -ENOMEM;
	u->client = client;
	u->token = token;
	u->memory = memory;
	spin_lock(&anv_umem_lock);
	list_add_tail(&u->head, &anv_umems);
	spin_unlock(&anv_umem_lock);
	return 0;
}

static void umem_del(struct nvkm_client *client, u64 token)
{
	struct anv_umem *u, *t;
	spin_lock(&anv_umem_lock);
	list_for_each_entry_safe(u, t, &anv_umems, head) {
		if (u->client == client && u->token == token) {
			list_del(&u->head);
			kfree(u);
		}
	}
	spin_unlock(&anv_umem_lock);
}

/* ---- nvkm_ioctl, as an nvif client sends it ---- */
static struct nvkm_device *disp_device(struct anv_disp *d) { return &d->adev->npci.device; }

static int disp_ioctl(struct anv_disp *d, u8 type, u64 object, void *args, u32 argc)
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
	ret = nvkm_ioctl(d->client, io, size, NULL);
	if (argc)
		memcpy(args, io->data, argc);
	kfree(io);
	return ret;
}

static int obj_new(struct anv_disp *d, u64 parent, u32 handle, s32 oclass, void *args, u32 argc, u64 *token)
{
	struct nvif_ioctl_new_v0 *nw;
	u32 size = sizeof(*nw) + argc;
	int ret;

	if (!(nw = kzalloc(size, GFP_KERNEL)))
		return -ENOMEM;
	nw->version = 0;
	nw->object = ++d->next_token;
	nw->handle = handle;
	nw->oclass = oclass;
	if (argc)
		memcpy(nw->data, args, argc);
	ret = disp_ioctl(d, NVIF_IOCTL_V0_NEW, parent, nw, size);
	if (ret == 0) {
		*token = nw->object;
		if (argc)
			memcpy(args, nw->data, argc);
	}
	kfree(nw);
	return ret;
}

static void obj_del(struct anv_disp *d, u64 *token)
{
	if (*token) {
		disp_ioctl(d, NVIF_IOCTL_V0_DEL, *token, NULL, 0);
		*token = 0;
	}
}

static int obj_mthd(struct anv_disp *d, u64 token, u8 mthd, void *args, u32 argc)
{
	struct nvif_ioctl_mthd_v0 *m;
	u32 size = sizeof(*m) + argc;
	int ret;

	if (!(m = kzalloc(size, GFP_KERNEL)))
		return -ENOMEM;
	m->version = 0;
	m->method = mthd;
	memcpy(m->data, args, argc);
	ret = disp_ioctl(d, NVIF_IOCTL_V0_MTHD, token, m, size);
	memcpy(args, m->data, argc);
	kfree(m);
	return ret;
}

static struct nvkm_object *obj_find(struct anv_disp *d, u64 token)
{
	struct nvkm_object *object = nvkm_object_search(d->client, token, NULL);
	return IS_ERR(object) ? NULL : object;
}

/* ---- waiting ---- */
static u64 now_ns(void) { return mk_now_ns(); }

#define disp_wait(ms, cond) ({								\
	u64 _end = now_ns() + (u64)(ms) * 1000000ULL;					\
	int _ret = 0;									\
	while (!(cond)) {								\
		if (now_ns() > _end) {							\
			_ret = -ETIMEDOUT;						\
			break;								\
		}									\
		usleep_range(50, 100);							\
	}										\
	_ret;										\
})

/* ---- channels ---- */
static u32 chan_get(struct anv_disp *d, struct anv_chan *c) { return nvkm_rd32(disp_device(d), c->user + 4) & 0xffc; }

static int chan_idle(struct anv_disp *d, struct anv_chan *c)
{
	return disp_wait(ANV_WAIT_MS, chan_get(d, c) == c->put);
}

static void chan_kick(struct anv_disp *d, struct anv_chan *c)
{
	wmb();
	c->put = c->cur;
	nvkm_wr32(disp_device(d), c->user, c->put);
}

/* room for ndw method words after the current PUT; wraps the ring (JUMP to 0) once the engine has caught up */
static int chan_begin(struct anv_disp *d, struct anv_chan *c, u32 ndw)
{
	int ret;
	if (c->put + ndw * 4 + 4 > ANV_PUSH_SIZE) {
		if ((ret = chan_idle(d, c)))
			return ret;
		c->pb[c->put / 4] = NVDEF(NV507C, DMA, OPCODE, JUMP) | NVVAL(NV507C, DMA, JUMP_OFFSET, 0);
		c->cur = 0;
		chan_kick(d, c);
		if ((ret = chan_idle(d, c)))
			return ret;
	}
	c->cur = c->put;
	return 0;
}

static void chan_mthd(struct anv_chan *c, u32 mthd, u32 data)
{
	c->pb[c->cur / 4] = NVDEF(NV507C, DMA, OPCODE, METHOD) | NVVAL(NV507C, DMA, METHOD_COUNT, 1) |
			    NVVAL(NV507C, DMA, METHOD_OFFSET, mthd >> 2);
	c->pb[c->cur / 4 + 1] = data;
	c->cur += 8;
}

static int awaken_ntfy(struct nvkm_event_ntfy *ntfy, u32 bits)
{
	struct anv_chan *c = container_of(ntfy, struct anv_chan, awaken);
	atomic_inc(&c->awakens);
	return NVKM_EVENT_KEEP;
}

static u32 ntfy_rd(struct anv_chan *c)
{
	u32 v;
	nvkm_kmap(c->ntfy);
	v = nvkm_ro32(c->ntfy, 0);
	nvkm_done(c->ntfy);
	return v;
}

static void ntfy_wr(struct anv_chan *c, u32 v)
{
	nvkm_kmap(c->ntfy);
	nvkm_wo32(c->ntfy, 0, v);
	nvkm_done(c->ntfy);
}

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

static void chan_del(struct anv_disp *d, struct anv_chan *c)
{
	if (c->awaken.event)
		nvkm_event_ntfy_del(&c->awaken);
	obj_del(d, &c->token);		/* the channel's context DMAs go with it */
	if (c->push_token)
		umem_del(d->client, c->push_token);
	c->push_token = 0;
	if (c->pb)
		vunmap(c->pb);
	c->pb = NULL;
	nvkm_memory_unref(&c->push);
	nvkm_memory_unref(&c->ntfy);
	c->live = false;
}

static int chan_new(struct anv_disp *d, struct anv_chan *c, s32 oclass, int id)
{
	struct nvkm_device *device = disp_device(d);
	struct nvkm_mmu *mmu = device->mmu;
	union nvif_disp_chan_args args = {};
	struct nv_dma_v0 dma = {};
	struct nvif_ioctl_map_v0 map = {};
	struct nvkm_object *object;
	u64 ctx;
	int type, ret;

	memset(c, 0, sizeof(*c));
	type = mmu_type(mmu, NVKM_MEM_HOST | NVKM_MEM_COHERENT | NVKM_MEM_MAPPABLE, NVKM_MEM_UNCACHED);
	if (type < 0)
		return -ENODEV;
	if ((ret = nvkm_mem_new_type(mmu, type, PAGE_SHIFT, ANV_PUSH_SIZE, NULL, 0, &c->push)))
		return ret;
	if ((ret = nvkm_mem_map_host(c->push, (void **)&c->pb)))
		goto fail;
	memset(c->pb, 0, ANV_PUSH_SIZE);
	c->push_token = ++d->next_token;
	if ((ret = umem_add(d->client, c->push_token, c->push)))
		goto fail;

	if ((ret = nvkm_memory_new(device, NVKM_MEM_TARGET_INST, 0x1000, 0x1000, true, &c->ntfy)))
		goto fail;

	args.v0.version = 0;
	args.v0.id = id;
	args.v0.pushbuf = c->push_token;
	if ((ret = obj_new(d, d->disp_token, 0, oclass, &args, sizeof(args.v0), &c->token)))
		goto fail;
	object = obj_find(d, c->token);
	c->chid = nvkm_disp_chan(object)->chid.user;

	ret = disp_ioctl(d, NVIF_IOCTL_V0_MAP, c->token, &map, sizeof(map));
	if (ret)
		goto fail;
	c->user = map.handle - device->func->resource_addr(device, NVKM_BAR0_PRI);
	c->put = c->cur = nvkm_rd32(device, c->user) & 0xffc;

	/* scan-out from anywhere in VRAM; the notifier's own 4 KiB (its offsets are 12-bit) */
	dma.version = 0;
	dma.target = NV_DMA_V0_TARGET_VRAM;
	dma.access = NV_DMA_V0_ACCESS_RDWR;
	dma.start = 0;
	dma.limit = device->fb->ram->size - 1;
	if ((ret = obj_new(d, c->token, ANV_HANDLE_ISO, NV_DMA_IN_MEMORY, &dma, sizeof(dma), &ctx)))
		goto fail;
	dma.start = nvkm_memory_addr(c->ntfy);
	dma.limit = dma.start + 0xfff;
	if ((ret = obj_new(d, c->token, ANV_HANDLE_NTFY, NV_DMA_IN_MEMORY, &dma, sizeof(dma), &ctx)))
		goto fail;

	atomic_set(&c->awakens, 0);
	nvkm_event_ntfy_add(&device->disp->uevent, c->chid, NVKM_DISP_EVENT_CHAN_AWAKEN, false, awaken_ntfy,
			    &c->awaken);
	nvkm_event_ntfy_allow(&c->awaken);
	c->live = true;
	return 0;
fail:
	chan_del(d, c);
	return ret;
}

/* send what was built since chan_begin with an UPDATE that writes the notifier and raises the awaken interrupt,
 * and wait for the update to complete */
static int core_update(struct anv_disp *d)
{
	struct anv_chan *c = &d->core;
	u32 before;
	int ret;

	chan_mthd(c, NV507D_SET_CONTEXT_DMA_NOTIFIER, ANV_HANDLE_NTFY);
	chan_mthd(c, NV507D_SET_NOTIFIER_CONTROL, NVDEF(NV507D, SET_NOTIFIER_CONTROL, MODE, WRITE_AWAKEN) |
						  NVVAL(NV507D, SET_NOTIFIER_CONTROL, OFFSET, 0) |
						  NVDEF(NV507D, SET_NOTIFIER_CONTROL, NOTIFY, ENABLE));
	chan_mthd(c, NV507D_UPDATE, 0);
	ntfy_wr(c, 0);
	before = atomic_read(&c->awakens);
	chan_kick(d, c);
	if ((ret = chan_idle(d, c)))
		return ret;
	return disp_wait(ANV_WAIT_MS, atomic_read(&c->awakens) != before ||
			 NVVAL_GET(ntfy_rd(c), NV_DISP_CORE_NOTIFIER_1, COMPLETION_0, DONE));
}

static void base_update(struct anv_disp *d, struct anv_head *h)
{
	struct anv_chan *c = &h->base;
	chan_mthd(c, NV507C_SET_CONTEXT_DMA_NOTIFIER, ANV_HANDLE_NTFY);
	chan_mthd(c, NV507C_SET_NOTIFIER_CONTROL, NVDEF(NV507C, SET_NOTIFIER_CONTROL, MODE, WRITE_AWAKEN) |
						  NVVAL(NV507C, SET_NOTIFIER_CONTROL, OFFSET, 0));
	chan_mthd(c, NV507C_UPDATE, 0);
	ntfy_wr(c, NVDEF(NV_DISP_BASE_NOTIFIER_1, _0, STATUS, NOT_BEGUN));
	h->flip_awakens = atomic_read(&c->awakens);
	h->flip_seq++;
	chan_kick(d, c);
}

static bool base_latched(struct anv_head *h)
{
	return atomic_read(&h->base.awakens) != h->flip_awakens ||
	       NVVAL_TEST(ntfy_rd(&h->base), NV_DISP_BASE_NOTIFIER_1, _0, STATUS, ==,
			  NV_DISP_BASE_NOTIFIER_1__0_STATUS_FINISHED);
}

static struct anv_disp *disp_get(struct anv_device *adev, int *pret);

/* ---- surfaces ---- */
static u32 surf_format(u32 format)
{
	return format == 1 ? NV907D_HEAD_SET_PARAMS_FORMAT_A2B10G10R10 : NV907D_HEAD_SET_PARAMS_FORMAT_A8R8G8B8;
}

int anv_disp_surface_alloc(struct anv_device *adev, uint32_t width, uint32_t height, uint32_t format,
			   struct anv_surface *out)
{
	struct nvkm_device *device = &adev->npci.device;
	struct nvkm_mmu *mmu = device->mmu;
	struct gf100_mem_v0 args = { .version = 0, .contig = 1 };
	struct gf100_mem_map_v0 margs = { .version = 0, .ro = 0, .kind = 0 };
	struct anv_disp_surf *s;
	struct anv_disp *d;
	u64 addr, size;
	int type, ret;

	memset(out, 0, sizeof(*out));
	if (!width || !height || width > 16384 || height > 16384 || format > 1)
		return -EINVAL;
	if (!(d = disp_get(adev, &ret)))
		return ret;
	type = mmu_type(mmu, NVKM_MEM_VRAM | NVKM_MEM_DISP | NVKM_MEM_MAPPABLE, NVKM_MEM_UNCACHED);
	if (type < 0 || !(s = kzalloc(sizeof(*s), GFP_KERNEL))) {
		mutex_unlock(&d->mutex);
		return type < 0 ? -ENODEV : -ENOMEM;
	}

	out->width = width;
	out->height = height;
	out->format = format;
	out->pitch = ALIGN(width * 4, 256);		/* HEAD_SET_STORAGE.PITCH counts 256-byte units (20:8) */
	out->size = ALIGN((u64)out->pitch * height, 0x1000);

	ret = nvkm_mem_new_type(mmu, type, 12, out->size, &args, sizeof(args), &s->memory);
	if (ret)
		goto fail;
	ret = mmu->func->mem.umap(mmu, s->memory, &margs, sizeof(margs), &addr, &size, &s->vma);
	if (ret)
		goto fail;
	if (!(s->map = ioremap_wc(addr, size))) {
		ret = -ENOMEM;
		goto fail;
	}
	out->vram = nvkm_memory_addr(s->memory);
	out->cpu_phys = addr;
	out->cpu = (void __force *)s->map;
	out->priv = s;
	list_add_tail(&s->head, &d->surfs);
	mutex_unlock(&d->mutex);
	return 0;
fail:
	if (s->vma)
		nvkm_vmm_put(nvkm_bar_bar1_vmm(device), &s->vma);
	nvkm_memory_unref(&s->memory);
	kfree(s);
	memset(out, 0, sizeof(*out));
	mutex_unlock(&d->mutex);
	return ret;
}

struct nvkm_memory *anv_disp_surface_memory(const struct anv_surface *surf)
{
	struct anv_disp_surf *s = surf ? surf->priv : NULL;
	return s && !s->dead && s->memory ? nvkm_memory_ref(s->memory) : NULL;
}

static void surf_release(struct anv_device *adev, struct anv_disp_surf *s)
{
	if (s->map)
		iounmap(s->map);
	s->map = NULL;
	if (s->vma)
		nvkm_vmm_put(nvkm_bar_bar1_vmm(&adev->npci.device), &s->vma);
	nvkm_memory_unref(&s->memory);
	s->dead = true;
}

/* VRAM for the display's own tables, mapped write-combined through BAR1 (as scan-out surfaces) */
static int vbuf_new(struct anv_disp *d, u64 size, struct anv_vbuf *v)
{
	struct nvkm_device *device = disp_device(d);
	struct nvkm_mmu *mmu = device->mmu;
	struct gf100_mem_v0 args = { .version = 0, .contig = 1 };
	struct gf100_mem_map_v0 margs = { .version = 0, .ro = 0, .kind = 0 };
	u64 addr, len;
	int type, ret;

	memset(v, 0, sizeof(*v));
	type = mmu_type(mmu, NVKM_MEM_VRAM | NVKM_MEM_DISP | NVKM_MEM_MAPPABLE, NVKM_MEM_UNCACHED);
	if (type < 0)
		return -ENODEV;
	size = ALIGN(size, 0x1000);
	if ((ret = nvkm_mem_new_type(mmu, type, 12, size, &args, sizeof(args), &v->memory)))
		return ret;
	ret = mmu->func->mem.umap(mmu, v->memory, &margs, sizeof(margs), &addr, &len, &v->vma);
	if (!ret && !(v->map = ioremap_wc(addr, len)))
		ret = -ENOMEM;
	if (ret) {
		if (v->vma)
			nvkm_vmm_put(nvkm_bar_bar1_vmm(device), &v->vma);
		nvkm_memory_unref(&v->memory);
		memset(v, 0, sizeof(*v));
		return ret;
	}
	v->addr = nvkm_memory_addr(v->memory);
	v->size = size;
	memset_io(v->map, 0, size);
	return 0;
}

static void vbuf_free(struct anv_disp *d, struct anv_vbuf *v)
{
	if (v->map)
		iounmap(v->map);
	if (v->vma)
		nvkm_vmm_put(nvkm_bar_bar1_vmm(disp_device(d)), &v->vma);
	nvkm_memory_unref(&v->memory);
	memset(v, 0, sizeof(*v));
}

/* the VRAM behind a head's LUTs and cursor images (the tables and the image stay, for a rebuilt client) */
static void head_vbufs_free(struct anv_disp *d, struct anv_head *h)
{
	for (int i = 0; i < 2; i++) {
		vbuf_free(d, &h->lut[i]);
		vbuf_free(d, &h->curs[i]);
	}
	h->lut_live = h->curs_live = -1;
	h->curs_shown = false;
}

void anv_disp_surface_free(struct anv_device *adev, struct anv_surface *surf)
{
	struct anv_disp_surf *s = surf->priv;
	if (!s)
		return;
	if (adev->disp) {
		mutex_lock(&adev->disp->mutex);
		for (int i = 0; i < ANV_HEADS; i++)
			WARN_ON(adev->disp->head[i].lit && adev->disp->head[i].surf.priv == s);
		if (!s->dead) {
			list_del(&s->head);
			surf_release(adev, s);
		}
		mutex_unlock(&adev->disp->mutex);
	}
	kfree(s);
	memset(surf, 0, sizeof(*surf));
}


/* ---- events ---- */
static int vblank_ntfy(struct nvkm_event_ntfy *ntfy, u32 bits)
{
	struct anv_head *h = container_of(ntfy, struct anv_head, vblank);
	anv_vblank_fn *fn = READ_ONCE(h->d->vblank_fn);
	if (fn)
		fn(h->d->cb_arg, h->id, now_ns());
	return NVKM_EVENT_KEEP;
}

/* hot-plug is reported from a work item: the GPIO event runs in nvkm's interrupt path, and the kext's handler
 * will want to call anv_disp_detect/anv_disp_edid, which take the display lock */
static void hotplug_work(struct work_struct *work)
{
	struct anv_disp *d = container_of(work, struct anv_disp, hotplug_work);
	u32 conns = atomic_xchg(&d->hotplug_pending, 0);
	anv_hotplug_fn *fn = READ_ONCE(d->hotplug_fn);

	for (int i = 0; i < ANV_OUTPS; i++) {
		struct anv_outp *o = &d->outp[i];
		if (o->present && o->info.connector < 32 && (conns & BIT(o->info.connector)) && fn)
			fn(d->cb_arg, o->info.index);
	}
}

static int hpd_ntfy(struct nvkm_event_ntfy *ntfy, u32 bits)
{
	struct anv_hpd *hpd = container_of(ntfy, struct anv_hpd, ntfy);
	atomic_or(BIT(hpd->conn), &hpd->d->hotplug_pending);
	schedule_work(&hpd->d->hotplug_work);
	return NVKM_EVENT_KEEP;
}

/* ---- the client and its objects ---- */
static int client_event(u64 token, void *argv, u32 argc) { return 0; }

static s32 user_class(struct nvkm_disp *disp, u32 low)
{
	for (int i = 0; disp->func->user[i].ctor; i++)
		if ((disp->func->user[i].base.oclass & 0xff) == low)
			return disp->func->user[i].base.oclass;
	return 0;
}

static void outp_describe(struct anv_outp *o, const union nvif_outp_args *a)
{
	struct nvkm_outp *outp = o->outp;
	u8 ctype = outp->conn ? outp->conn->info.type : 0;
	const char *kind = "?";

	o->proto = a->v0.proto;
	switch (a->v0.proto) {
	case NVIF_OUTP_V0_PROTO_DP:
		o->info.type = ctype == DCB_CONNECTOR_eDP ? ANV_OUT_EDP : ANV_OUT_DP;
		kind = ctype == DCB_CONNECTOR_eDP ? "eDP" : "DP";
		break;
	case NVIF_OUTP_V0_PROTO_TMDS:
		if (ctype == DCB_CONNECTOR_HDMI_0 || ctype == DCB_CONNECTOR_HDMI_1 || ctype == DCB_CONNECTOR_HDMI_C) {
			o->info.type = ANV_OUT_HDMI;
			kind = "HDMI";
		} else {
			o->info.type = ANV_OUT_DVI;
			kind = "DVI";
		}
		break;
	case NVIF_OUTP_V0_PROTO_RGB_CRT:
		o->info.type = ANV_OUT_ANALOG;
		kind = "VGA";
		break;
	default:
		o->info.type = ANV_OUT_UNKNOWN;
		break;
	}
	o->info.index = outp->index;
	o->info.heads = a->v0.heads;
	o->info.connector = a->v0.conn;
	o->info.connected = -1;
	o->or = -1;
	snprintf(o->info.name, sizeof(o->info.name), "%s-%u (%s%d)", kind, a->v0.conn,
		 a->v0.type == NVIF_OUTP_V0_TYPE_DAC ? "DAC" : "SOR", ffs(outp->info.or) - 1);
	o->head = -1;
}

static void disp_down(struct anv_disp *d);
static int head_off(struct anv_disp *d, struct anv_head *h, struct anv_outp *o);
static struct anv_outp *outp_get(struct anv_disp *d, uint32_t index);

static int disp_up(struct anv_disp *d)
{
	struct nvkm_device *device = disp_device(d);
	struct nvkm_disp *disp = device->disp;
	union nvif_disp_args da = {};
	struct nvkm_conn *conn;
	int ret, i;

	if (!disp || !device->gpio || !device->i2c)
		return -ENODEV;
	if ((ret = nvkm_client_new("anv-disp", d->adev->handle, NULL, NULL, client_event, &d->client)))
		return ret;
	d->next_token = 0;
	d->live = true;
	if ((ret = obj_new(d, 0, 0, NV_DEVICE, NULL, 0, &d->device_token)))
		goto fail;
	/* creating the display object runs the engine's one-time init (heads, ORs, outputs from the DCB) */
	da.v0.version = 0;
	if ((ret = obj_new(d, d->device_token, 0, disp->func->root.oclass, &da, sizeof(da.v0), &d->disp_token)))
		goto fail;
	d->head_mask = da.v0.head_mask;
	d->outp_mask = da.v0.outp_mask;
	d->conn_mask = da.v0.conn_mask;
	/* nvkm takes the heads present from 0x612004 bits 3:0 and their number from 0x022448, and the SORs from
	 * 0x612004 bits 15:8 (disp/gf119.c): a card (or model) that answers 0 there has no display; say so once, plainly,
	 * rather than leave it to the per-output "!ior" warnings */
	if (!d->head_mask)
		nvkm_error(&disp->engine.subdev, "anv: no display heads (0x612004 = %08x, 0x022448 = %08x): no display "
			   "on this card\n", nvkm_rd32(disp->engine.subdev.device, 0x612004),
			   nvkm_rd32(disp->engine.subdev.device, 0x022448));

	for (i = 0; i < ANV_HEADS; i++) {
		struct anv_head *h = &d->head[i];
		h->d = d;
		h->id = i;
		h->present = d->head_mask & BIT(i);
		h->lit = false;
		h->output = -1;
		h->lut_live = h->curs_live = -1;	/* the VRAM went with the last client (disp_down) */
		h->curs_shown = h->curs_chan = false;
	}

	for (i = 0; i < ANV_OUTPS; i++) {
		struct anv_outp *o = &d->outp[i];
		union nvif_outp_args oa = {};

		memset(o, 0, sizeof(*o));
		o->head = -1;
		if (!(d->outp_mask & BIT(i)))
			continue;
		oa.v0.version = 0;
		oa.v0.id = i;
		if ((ret = obj_new(d, d->disp_token, 0, NVIF_CLASS_OUTP, &oa, sizeof(oa.v0), &o->token)))
			goto fail;
		o->outp = container_of(obj_find(d, o->token), struct nvkm_outp, object);
		o->present = true;
		outp_describe(o, &oa);
		if (oa.v0.proto == NVIF_OUTP_V0_PROTO_DP) {
			/* keep the AUX channel powered and the pad in AUX mode, for HPD and transfers at any time */
			union nvif_outp_dp_aux_pwr_args pa = { .v0.version = 0, .v0.state = 1 };
			obj_mthd(d, o->token, NVIF_OUTP_V0_DP_AUX_PWR, &pa, sizeof(pa.v0));
		}
	}

	list_for_each_entry(conn, &disp->conns, head) {
		struct anv_hpd *hpd;
		if (conn->index < 0 || conn->index >= ANV_OUTPS || conn->info.hpd == DCB_GPIO_UNUSED)
			continue;
		hpd = &d->hpd[conn->index];
		hpd->d = d;
		hpd->conn = conn->index;
		nvkm_event_ntfy_add(&device->gpio->event, conn->info.hpd, NVKM_GPIO_TOGGLED, false, hpd_ntfy,
				    &hpd->ntfy);
		nvkm_event_ntfy_allow(&hpd->ntfy);
	}
	return 0;
fail:
	disp_down(d);
	return ret;
}

static void outp_release(struct anv_disp *d, struct anv_outp *o)
{
	union nvif_outp_release_args ra = {};
	if (o->outp && o->outp->ior)
		obj_mthd(d, o->token, NVIF_OUTP_V0_RELEASE, &ra, 0);
	o->head = -1;
}

static void disp_down(struct anv_disp *d)
{
	struct nvkm_object *object;
	int i;

	if (!d->live)
		return;
	/* heads go dark the orderly way while the channels still exist */
	for (i = 0; i < ANV_HEADS; i++)
		if (d->head[i].lit)
			head_off(d, &d->head[i], outp_get(d, d->head[i].output));
	for (i = 0; i < ANV_OUTPS; i++)
		if (d->hpd[i].ntfy.event)
			nvkm_event_ntfy_del(&d->hpd[i].ntfy);
	cancel_work_sync(&d->hotplug_work);
	for (i = 0; i < ANV_HEADS; i++) {
		struct anv_head *h = &d->head[i];
		if (h->vblank.event)
			nvkm_event_ntfy_del(&h->vblank);
		h->vblank_on = h->vblank_added = false;
		if (h->base.live)
			chan_del(d, &h->base);
		if (h->curs_chan)
			obj_del(d, &h->curs_token);
		h->curs_chan = false;
		head_vbufs_free(d, h);
		h->lit = false;
	}
	if (d->core.live)
		chan_del(d, &d->core);
	for (i = 0; i < ANV_OUTPS; i++) {
		struct anv_outp *o = &d->outp[i];
		if (o->present)
			outp_release(d, o);
		obj_del(d, &o->token);
		o->present = false;
	}
	obj_del(d, &d->disp_token);
	obj_del(d, &d->device_token);
	object = &d->client->object;
	nvkm_object_fini(object, NVKM_POWEROFF);
	nvkm_object_del(&object);
	d->client = NULL;
	d->live = false;
}

/* the display state for adev, set up on first use after anv_device_init; returned locked */
static struct anv_disp *disp_get(struct anv_device *adev, int *pret)
{
	struct anv_disp *d = adev->disp;
	int ret;

	if (!adev->inited) {
		*pret = -ENODEV;
		return NULL;
	}
	if (!d) {
		if (!(d = kzalloc(sizeof(*d), GFP_KERNEL))) {
			*pret = -ENOMEM;
			return NULL;
		}
		d->adev = adev;
		mutex_init(&d->mutex);
		INIT_LIST_HEAD(&d->surfs);
		INIT_WORK(&d->hotplug_work, hotplug_work);
		adev->disp = d;
	}
	mutex_lock(&d->mutex);
	if (!d->live && (ret = disp_up(d))) {
		mutex_unlock(&d->mutex);
		*pret = ret;
		return NULL;
	}
	return d;
}

void anv_disp_teardown(struct anv_device *adev, int final)
{
	struct anv_disp *d = adev->disp;
	struct anv_disp_surf *s, *t;

	if (!d)
		return;
	mutex_lock(&d->mutex);
	disp_down(d);
	if (!final) {
		mutex_unlock(&d->mutex);
		return;
	}
	list_for_each_entry_safe(s, t, &d->surfs, head) {
		list_del(&s->head);
		surf_release(adev, s);
	}
	for (int i = 0; i < ANV_HEADS; i++) {
		kfree(d->head[i].gamma);
		kfree(d->head[i].curs_img);
		d->head[i].gamma = NULL;
		d->head[i].curs_img = NULL;
	}
	mutex_unlock(&d->mutex);
	mutex_destroy(&d->mutex);
	kfree(d);
	adev->disp = NULL;
}

static struct anv_outp *outp_get(struct anv_disp *d, uint32_t index)
{
	return index < ANV_OUTPS && d->outp[index].present ? &d->outp[index] : NULL;
}

/* ---- heads, outputs, detection, EDID ---- */
int anv_disp_heads(struct anv_device *adev, uint32_t *count)
{
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);
	if (!d)
		return ret;
	*count = hweight32(d->head_mask);
	mutex_unlock(&d->mutex);
	return 0;
}

int anv_disp_outputs(struct anv_device *adev, struct anv_output *out, uint32_t max, uint32_t *count)
{
	int ret;
	uint32_t n = 0;
	struct anv_disp *d = disp_get(adev, &ret);
	if (!d)
		return ret;
	for (int i = 0; i < ANV_OUTPS; i++) {
		if (!d->outp[i].present)
			continue;
		if (n < max)
			out[n] = d->outp[i].info;
		n++;
	}
	*count = n;
	mutex_unlock(&d->mutex);
	return 0;
}

static struct i2c_adapter *outp_ddc(struct anv_outp *o)
{
	if (o->proto == NVIF_OUTP_V0_PROTO_DP)
		return o->outp->dp.aux ? &o->outp->dp.aux->i2c : NULL;
	return o->outp->i2c ? &o->outp->i2c->i2c : NULL;
}

/* one 128-byte EDID block over DDC (E-DDC: segment pointer at 0x30 for blocks 2 and up, EEPROM at 0x50) */
static int edid_block(struct i2c_adapter *adap, unsigned block, u8 *buf)
{
	u8 seg = block / 2, off = (block % 2) * 128;
	struct i2c_msg msgs[3] = {
		{ .addr = 0x30, .flags = 0, .len = 1, .buf = &seg },
		{ .addr = 0x50, .flags = 0, .len = 1, .buf = &off },
		{ .addr = 0x50, .flags = I2C_M_RD, .len = 128, .buf = buf },
	};
	int n = seg ? 3 : 2;
	return i2c_transfer(adap, seg ? msgs : msgs + 1, n) == n ? 0 : -EIO;
}

static bool edid_sum_ok(const u8 *b)
{
	u8 sum = 0;
	for (int i = 0; i < 128; i++)
		sum += b[i];
	return sum == 0;
}

static int edid_read(struct anv_outp *o, u8 *buf, u32 max, u32 *len)
{
	static const u8 header[8] = { 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00 };
	struct i2c_adapter *adap = outp_ddc(o);
	unsigned ext, b;

	*len = 0;
	if (!adap)
		return -ENODEV;
	if (max < 128)
		return -EINVAL;
	if (edid_block(adap, 0, buf))
		return -ENODEV;
	if (memcmp(buf, header, sizeof(header)) || !edid_sum_ok(buf))
		return -EIO;
	*len = 128;
	ext = buf[126];
	for (b = 1; b <= ext && (b + 1) * 128 <= max; b++) {
		if (edid_block(adap, b, buf + b * 128) || !edid_sum_ok(buf + b * 128))
			break;
		*len += 128;
	}
	return 0;
}

int anv_disp_detect(struct anv_device *adev, uint32_t output)
{
	union nvif_outp_detect_args da = { .v0.version = 0 };
	struct anv_outp *o;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	if (!(o = outp_get(d, output))) {
		ret = -EINVAL;
		goto done;
	}
	ret = obj_mthd(d, o->token, NVIF_OUTP_V0_DETECT, &da, sizeof(da.v0));
	if (ret == 0) {
		if (da.v0.status == NVIF_OUTP_DETECT_V0_PRESENT)
			ret = 1;
		else if (da.v0.status == NVIF_OUTP_DETECT_V0_NOT_PRESENT)
			ret = 0;
		if (ret == 0)
			memset(&o->sink, 0, sizeof(o->sink));	/* gone: the next sink's EDID decides again */
		else {
			/* no hot-plug line: a sink is there if its EDID answers */
			u8 block[128];
			struct i2c_adapter *adap = outp_ddc(o);
			ret = adap && edid_block(adap, 0, block) == 0;
		}
		o->info.connected = ret;
	}
done:
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_edid(struct anv_device *adev, uint32_t output, uint8_t *buf, uint32_t max, uint32_t *len)
{
	struct anv_outp *o;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	*len = 0;
	ret = (o = outp_get(d, output)) ? edid_read(o, buf, max, len) : -EINVAL;
	/* what the sink says about HDMI, its TMDS limits and audio: the next mode set on this output goes by it */
	if (o && (ret || anv_cta_parse(buf, *len, &o->sink)))
		memset(&o->sink, 0, sizeof(o->sink));
	if (o && !ret)
		nvkm_debug(&disp_device(d)->disp->engine.subdev, "anv: %s: %s sink%s%s%s, %u SADs\n", o->info.name,
			   o->sink.hdmi ? "HDMI" : "DVI/DP", o->sink.hf ? ", HDMI 2.0" : "", o->sink.scdc ? ", SCDC" : "",
			   o->sink.qs ? ", RGB range selectable" : "", o->sink.nsad);
	mutex_unlock(&d->mutex);
	return ret;
}

/* ---- DisplayPort link ---- */
#define DP_AUX_NATIVE_WRITE 8			/* AUX request types (DisplayPort standard) */
#define DP_AUX_NATIVE_READ 9
static const u8 dp_bw_codes[] = { 0x06, 0x0a, 0x14, 0x1e };	/* 1.62, 2.7, 5.4, 8.1 Gb/s per lane */

static int dp_caps(struct anv_disp *d, struct anv_outp *o)
{
	union nvif_outp_dp_aux_xfer_args xa = {};
	int ret;

	xa.v0.version = 0;
	xa.v0.type = DP_AUX_NATIVE_READ;
	xa.v0.addr = 0x00000;			/* receiver capability field */
	xa.v0.size = DP_RECEIVER_CAP_SIZE;
	ret = obj_mthd(d, o->token, NVIF_OUTP_V0_DP_AUX_XFER, &xa, sizeof(xa.v0));
	if (ret)
		return ret < 0 ? ret : -EIO;	/* positive: the sink's AUX reply was not an ACK */
	memcpy(o->dpcd, xa.v0.data, DP_RECEIVER_CAP_SIZE);
	o->dpcd_valid = o->dpcd[0] != 0;
	return o->dpcd_valid ? 0 : -ENODEV;
}

static u8 dp_max_bw(struct anv_outp *o)
{
	return min(o->dpcd[1], o->outp->info.dpconf.link_bw);
}

static u8 dp_max_nr(struct anv_outp *o)
{
	u8 nr = min_t(u8, o->dpcd[2] & 0x1f, o->outp->info.dpconf.link_nr);
	return nr >= 4 ? 4 : nr >= 2 ? 2 : nr;
}

/* the link for a mode: all lanes, the lowest rate that carries 24-bit pixels (payload per lane after 8b/10b:
 * bw code * 27000 kB/s) */
static int dp_pick(struct anv_outp *o, const struct anv_mode *m, u8 *nr, u8 *bw)
{
	u64 need = (u64)m->pclk_khz * 3;
	*nr = dp_max_nr(o);
	for (unsigned i = 0; i < ARRAY_SIZE(dp_bw_codes); i++) {
		if (dp_bw_codes[i] > dp_max_bw(o))
			break;
		if ((u64)*nr * dp_bw_codes[i] * 27000 >= need) {
			*bw = dp_bw_codes[i];
			return *nr ? 0 : -EINVAL;
		}
	}
	return -ERANGE;
}

static int dp_train(struct anv_disp *d, struct anv_outp *o, u8 nr, u8 bw)
{
	union nvif_outp_dp_rates_args ra = {};
	union nvif_outp_dp_train_args ta = {};
	union nvif_outp_dp_aux_xfer_args xa = {};
	int n = 0, ret;

	/* the sink to full power (DPCD SET_POWER = D0) before training; a sink left in D3 does not train */
	xa.v0.version = 0;
	xa.v0.type = DP_AUX_NATIVE_WRITE;
	xa.v0.addr = 0x00600;
	xa.v0.size = 1;
	xa.v0.data[0] = 0x01;
	obj_mthd(d, o->token, NVIF_OUTP_V0_DP_AUX_XFER, &xa, sizeof(xa.v0));

	ra.v0.version = 0;
	for (unsigned i = 0; i < ARRAY_SIZE(dp_bw_codes) && dp_bw_codes[i] <= dp_max_bw(o); i++) {
		ra.v0.rate[n].dpcd = -1;	/* a standard rate (LINK_BW_SET), not an eDP rate-table index */
		ra.v0.rate[n].rate = dp_bw_codes[i] * 27000;
		n++;
	}
	ra.v0.rates = n;
	if ((ret = obj_mthd(d, o->token, NVIF_OUTP_V0_DP_RATES, &ra, sizeof(ra.v0))))
		return ret;

	ta.v0.version = 0;
	ta.v0.retrain = 0;
	ta.v0.mst = 0;
	ta.v0.lttprs = 0;
	ta.v0.post_lt_adj = 0;
	ta.v0.link_nr = nr;
	ta.v0.link_bw = bw * 27000;
	memcpy(ta.v0.dpcd, o->dpcd, sizeof(ta.v0.dpcd));
	ret = obj_mthd(d, o->token, NVIF_OUTP_V0_DP_TRAIN, &ta, sizeof(ta.v0));
	if (ret)
		nvkm_error(&disp_device(d)->disp->engine.subdev, "anv: %s: link training at %ux%02x failed (%d)\n",
			   o->info.name, nr, bw, ret);
	return ret ? -EIO : 0;
}

/* ---- modes ---- */
static int mode_check(const struct anv_mode *m)
{
	if (!m->pclk_khz || !m->h_active || !m->v_active || m->interlaced)
		return -EINVAL;
	if (!(m->h_active <= m->h_sync_start && m->h_sync_start < m->h_sync_end && m->h_sync_end <= m->h_total))
		return -EINVAL;
	if (!(m->v_active <= m->v_sync_start && m->v_sync_start < m->v_sync_end && m->v_sync_end <= m->v_total))
		return -EINVAL;
	if (m->h_total > 0x7fff || m->v_total > 0x7fff)	/* the raster fields are 15 bits */
		return -EINVAL;
	return 0;
}

/* Single link only. An HDMI connector's SOR goes to 600 MHz (GM20x HDMI 2.0: 340 MHz and above scrambled); any other
 * TMDS connector (DVI, a passive DP adapter) stays at 165 MHz. Within that, what the sink takes (anv_cta.h): DVI 165,
 * HDMI 340 or its VSDB's limit, HDMI 2.0 with SCDC its HF-VSDB's. No EDID: DVI. */
static u32 tmds_max_khz(const struct anv_outp *o)
{
	return anv_cta_tmds_max_khz(&o->sink, o->info.type == ANV_OUT_HDMI ? 600000u : 165000u);
}

static int outp_mode_valid(struct anv_disp *d, struct anv_outp *o, const struct anv_mode *m)
{
	u8 nr, bw;
	int ret;

	if ((ret = mode_check(m)))
		return ret;
	switch (o->proto) {
	case NVIF_OUTP_V0_PROTO_DP:
		if (!o->dpcd_valid && (ret = dp_caps(d, o)))
			return ret;
		return dp_pick(o, m, &nr, &bw);
	case NVIF_OUTP_V0_PROTO_TMDS:
		return m->pclk_khz <= tmds_max_khz(o) ? 0 : -ERANGE;
	case NVIF_OUTP_V0_PROTO_RGB_CRT:
		return m->pclk_khz <= 400000 ? 0 : -ERANGE;
	default:
		return -EINVAL;
	}
}

int anv_disp_mode_valid(struct anv_device *adev, uint32_t output, const struct anv_mode *mode)
{
	struct anv_outp *o;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);
	if (!d)
		return ret;
	ret = (o = outp_get(d, output)) ? outp_mode_valid(d, o, mode) : -EINVAL;
	mutex_unlock(&d->mutex);
	return ret;
}

/* ---- the core and base channel programming ---- */
static u32 sor_protocol(struct anv_outp *o)
{
	if (o->proto == NVIF_OUTP_V0_PROTO_DP)
		return o->link == 2 ? NV907D_SOR_SET_CONTROL_PROTOCOL_DP_B : NV907D_SOR_SET_CONTROL_PROTOCOL_DP_A;
	if (o->link == 3)
		return NV907D_SOR_SET_CONTROL_PROTOCOL_DUAL_TMDS;
	return o->link == 2 ? NV907D_SOR_SET_CONTROL_PROTOCOL_SINGLE_TMDS_B :
			      NV907D_SOR_SET_CONTROL_PROTOCOL_SINGLE_TMDS_A;
}

static void core_head_mode(struct anv_chan *c, int head, struct anv_outp *o, const struct anv_mode *m)
{
	const u32 hz = m->pclk_khz * 1000;
	const u32 bex = m->h_total - m->h_sync_start - 1, bey = m->v_total - m->v_sync_start - 1;

	chan_mthd(c, NV907D_SOR_SET_CONTROL(o->or),
		  NVVAL(NV907D, SOR_SET_CONTROL, OWNER_MASK, BIT(head)) |
		  NVVAL(NV907D, SOR_SET_CONTROL, PROTOCOL, sor_protocol(o)) |
		  NVDEF(NV907D, SOR_SET_CONTROL, DE_SYNC_POLARITY, POSITIVE_TRUE));
	chan_mthd(c, NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE(head),
		  NVDEF(NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, CRC_MODE, ACTIVE_RASTER) |
		  NVVAL(NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, HSYNC_POLARITY, m->h_sync_pos ?
			NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_HSYNC_POLARITY_POSITIVE_TRUE :
			NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_HSYNC_POLARITY_NEGATIVE_TRUE) |
		  NVVAL(NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, VSYNC_POLARITY, m->v_sync_pos ?
			NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_VSYNC_POLARITY_POSITIVE_TRUE :
			NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_VSYNC_POLARITY_NEGATIVE_TRUE) |
		  NVDEF(NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, PIXEL_DEPTH, BPP_24_444));
	chan_mthd(c, NV907D_HEAD_SET_CONTROL(head), NVDEF(NV907D, HEAD_SET_CONTROL, STRUCTURE, PROGRESSIVE));
	chan_mthd(c, NV907D_HEAD_SET_RASTER_SIZE(head),
		  NVVAL(NV907D, HEAD_SET_RASTER_SIZE, WIDTH, m->h_total) |
		  NVVAL(NV907D, HEAD_SET_RASTER_SIZE, HEIGHT, m->v_total));
	chan_mthd(c, NV907D_HEAD_SET_RASTER_SYNC_END(head),
		  NVVAL(NV907D, HEAD_SET_RASTER_SYNC_END, X, m->h_sync_end - m->h_sync_start - 1) |
		  NVVAL(NV907D, HEAD_SET_RASTER_SYNC_END, Y, m->v_sync_end - m->v_sync_start - 1));
	chan_mthd(c, NV907D_HEAD_SET_RASTER_BLANK_END(head),
		  NVVAL(NV907D, HEAD_SET_RASTER_BLANK_END, X, bex) | NVVAL(NV907D, HEAD_SET_RASTER_BLANK_END, Y, bey));
	chan_mthd(c, NV907D_HEAD_SET_RASTER_BLANK_START(head),
		  NVVAL(NV907D, HEAD_SET_RASTER_BLANK_START, X, bex + m->h_active) |
		  NVVAL(NV907D, HEAD_SET_RASTER_BLANK_START, Y, bey + m->v_active));
	chan_mthd(c, NV907D_HEAD_SET_RASTER_VERT_BLANK2(head), 0);
	chan_mthd(c, NV907D_HEAD_SET_PIXEL_CLOCK_FREQUENCY(head),
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_FREQUENCY, HERTZ, hz) |
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_FREQUENCY, ADJ1000DIV1001, 0));
	chan_mthd(c, NV907D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION(head),
		  NVDEF(NV907D, HEAD_SET_PIXEL_CLOCK_CONFIGURATION, MODE, CLK_CUSTOM) |
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_CONFIGURATION, NOT_DRIVER, 0) |
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_CONFIGURATION, ENABLE_HOPPING, 0));
	chan_mthd(c, NV907D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX(head),
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX, HERTZ, hz) |
		  NVVAL(NV907D, HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX, ADJ1000DIV1001, 0));
	chan_mthd(c, NV917D_HEAD_SET_DITHER_CONTROL(head), NVDEF(NV917D, HEAD_SET_DITHER_CONTROL, ENABLE, DISABLE));
	chan_mthd(c, NV907D_HEAD_SET_VIEWPORT_POINT_IN(head), 0);
	chan_mthd(c, NV907D_HEAD_SET_VIEWPORT_SIZE_IN(head),
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_IN, WIDTH, m->h_active) |
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_IN, HEIGHT, m->v_active));
	chan_mthd(c, NV907D_HEAD_SET_VIEWPORT_SIZE_OUT(head),
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT, WIDTH, m->h_active) |
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT, HEIGHT, m->v_active));
	chan_mthd(c, NV907D_HEAD_SET_VIEWPORT_SIZE_OUT_MIN(head),
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT_MIN, WIDTH, m->h_active) |
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT_MIN, HEIGHT, m->v_active));
	chan_mthd(c, NV907D_HEAD_SET_VIEWPORT_SIZE_OUT_MAX(head),
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT_MAX, WIDTH, m->h_active) |
		  NVVAL(NV907D, HEAD_SET_VIEWPORT_SIZE_OUT_MAX, HEIGHT, m->v_active));
	chan_mthd(c, NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS(head),
		  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, USABLE, TRUE) |
		  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, PIXEL_DEPTH, BPP_32) |
		  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, SUPER_SAMPLE, X1_AA) |
		  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, BASE_LUT, USAGE_NONE) |
		  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, OUTPUT_LUT, USAGE_1025));
	chan_mthd(c, NV907D_HEAD_SET_OVERLAY_USAGE_BOUNDS(head),
		  NVDEF(NV907D, HEAD_SET_OVERLAY_USAGE_BOUNDS, USABLE, FALSE));
}

static void core_head_surface(struct anv_chan *c, int head, const struct anv_surface *s)
{
	chan_mthd(c, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(head), ANV_HANDLE_ISO);
	chan_mthd(c, NV907D_HEAD_SET_OFFSET(head), NVVAL(NV907D, HEAD_SET_OFFSET, ORIGIN, s->vram >> 8));
	chan_mthd(c, NV907D_HEAD_SET_SIZE(head),
		  NVVAL(NV907D, HEAD_SET_SIZE, WIDTH, s->width) | NVVAL(NV907D, HEAD_SET_SIZE, HEIGHT, s->height));
	chan_mthd(c, NV907D_HEAD_SET_STORAGE(head),
		  NVDEF(NV907D, HEAD_SET_STORAGE, BLOCK_HEIGHT, ONE_GOB) |
		  NVVAL(NV907D, HEAD_SET_STORAGE, PITCH, s->pitch >> 8) |
		  NVDEF(NV907D, HEAD_SET_STORAGE, MEMORY_LAYOUT, PITCH));
	chan_mthd(c, NV907D_HEAD_SET_PARAMS(head),
		  NVVAL(NV907D, HEAD_SET_PARAMS, FORMAT, surf_format(s->format)) |
		  NVDEF(NV907D, HEAD_SET_PARAMS, SUPER_SAMPLE, X1_AA) |
		  NVDEF(NV907D, HEAD_SET_PARAMS, GAMMA, LINEAR));
}

static void base_surface(struct anv_chan *c, const struct anv_surface *s)
{
	chan_mthd(c, NV907C_SET_CONTEXT_DMAS_ISO(0), ANV_HANDLE_ISO);
	chan_mthd(c, NV907C_SURFACE_SET_OFFSET(0, 0), NVVAL(NV907C, SURFACE_SET_OFFSET, ORIGIN, s->vram >> 8));
	chan_mthd(c, NV907C_SURFACE_SET_SIZE(0),
		  NVVAL(NV907C, SURFACE_SET_SIZE, WIDTH, s->width) | NVVAL(NV907C, SURFACE_SET_SIZE, HEIGHT, s->height));
	chan_mthd(c, NV907C_SURFACE_SET_STORAGE(0),
		  NVDEF(NV907C, SURFACE_SET_STORAGE, BLOCK_HEIGHT, ONE_GOB) |
		  NVVAL(NV907C, SURFACE_SET_STORAGE, PITCH, s->pitch >> 8) |
		  NVDEF(NV907C, SURFACE_SET_STORAGE, MEMORY_LAYOUT, PITCH));
	chan_mthd(c, NV907C_SURFACE_SET_PARAMS(0),
		  NVVAL(NV907C, SURFACE_SET_PARAMS, FORMAT, s->format == 1 ?
			NV907C_SURFACE_SET_PARAMS_FORMAT_A2B10G10R10 : NV907C_SURFACE_SET_PARAMS_FORMAT_A8R8G8B8) |
		  NVDEF(NV907C, SURFACE_SET_PARAMS, SUPER_SAMPLE, X1_AA) |
		  NVDEF(NV907C, SURFACE_SET_PARAMS, GAMMA, LINEAR) |
		  NVDEF(NV907C, SURFACE_SET_PARAMS, LAYOUT, FRM));
}

/* ---- HDMI: SCDC, nvkm's HDMI control and InfoFrames, audio ---- */
static int scdc_write(struct i2c_adapter *adap, u8 reg, u8 val)
{
	u8 b[2] = { reg, val };
	struct i2c_msg msg = { .addr = ANV_SCDC_ADDR, .flags = 0, .len = 2, .buf = b };
	return i2c_transfer(adap, &msg, 1) == 1 ? 0 : -EIO;
}

static int scdc_read(struct i2c_adapter *adap, u8 reg, u8 *val)
{
	struct i2c_msg msgs[2] = {
		{ .addr = ANV_SCDC_ADDR, .flags = 0, .len = 1, .buf = &reg },
		{ .addr = ANV_SCDC_ADDR, .flags = I2C_M_RD, .len = 1, .buf = val },
	};
	return i2c_transfer(adap, msgs, 2) == 2 ? 0 : -EIO;
}

/* the sink told whether the link is scrambled at a 1/40 clock (both or neither, HDMI 2.0 SCDC TMDS_Config), with the
 * TMDS output still off; Source_Version 1 when it has a Sink_Version */
static int scdc_config(struct anv_disp *d, struct anv_outp *o, bool scramble)
{
	struct i2c_adapter *adap = outp_ddc(o);
	u8 ver = 0;
	int ret;
	if (!adap)
		return -ENODEV;
	if (!scdc_read(adap, ANV_SCDC_SINK_VERSION, &ver) && ver)
		scdc_write(adap, ANV_SCDC_SOURCE_VERSION, 1);
	ret = scdc_write(adap, ANV_SCDC_TMDS_CONFIG, scramble ? 0x03 : 0x00);
	o->scrambled = scramble && !ret;
	if (ret)
		nvkm_warn(&disp_device(d)->disp->engine.subdev, "anv: %s: SCDC TMDS_Config write failed (%d)\n",
			  o->info.name, ret);
	return ret;
}

/* Audio/control packets that fit into the horizontal blank, after the HDCP rekey window: 32 pixel clocks per data
 * island packet, 18 for the preamble, guard bands and control period around them (HDMI 1.4b data island timing),
 * at most 31 (the field is 5 bits) */
#define HDMI_REKEY 56
static u8 hdmi_max_ac_packet(const struct anv_mode *m)
{
	u32 blank = m->h_total - m->h_active;
	u32 n = blank > HDMI_REKEY + 18 ? (blank - HDMI_REKEY - 18) / 32 : 0;
	return n > 0x1f ? 0x1f : (u8)n;
}

static int send_infoframe(struct anv_disp *d, struct anv_outp *o, int head, u8 type, const u8 *data, u32 size)
{
	struct {
		struct nvif_outp_infoframe_v0 v0;
		u8 data[17];
	} a = {};
	a.v0.version = 0;
	a.v0.type = type;
	a.v0.head = head;
	if (size > sizeof(a.data))
		return -EINVAL;
	memcpy(a.data, data, size);
	return obj_mthd(d, o->token, NVIF_OUTP_V0_INFOFRAME, &a, sizeof(a.v0) + size);
}

/* HDMI mode for a lit-to-be head on o (acquired, not lit yet): SCDC, HDMI control, InfoFrames. DVI sinks: nothing. */
static int hdmi_on(struct anv_disp *d, struct anv_outp *o, struct anv_head *h, const struct anv_mode *m)
{
	union nvif_outp_hdmi_args ha = {};
	u8 avi[17], vsi[9];
	bool scramble = m->pclk_khz > 340000;
	int ret, n;

	o->hdmi_on = false;
	h->limited = false;
	if (o->proto != NVIF_OUTP_V0_PROTO_TMDS || !o->sink.hdmi)
		return 0;
	if (scramble && !(o->sink.hf && o->sink.scdc))
		return -ERANGE;
	if (o->sink.scdc && (ret = scdc_config(d, o, scramble)) && scramble)
		return ret;
	ha.v0.version = 0;
	ha.v0.head = h->id;
	ha.v0.enable = 1;
	ha.v0.max_ac_packet = hdmi_max_ac_packet(m);
	ha.v0.rekey = HDMI_REKEY;
	ha.v0.scdc = o->sink.scdc;
	ha.v0.scdc_scrambling = scramble;
	ha.v0.scdc_low_rates = 0;	/* below 340 MHz never scrambled (whatever LTE_340Mcsc_Scramble says) */
	ha.v0.khz = m->pclk_khz;
	if ((ret = obj_mthd(d, o->token, NVIF_OUTP_V0_HDMI, &ha, sizeof(ha.v0))))
		return ret;
	o->hdmi_on = true;
	anv_cta_avi(&o->sink, m, avi);
	if ((ret = send_infoframe(d, o, h->id, NVIF_OUTP_INFOFRAME_V0_AVI, avi, sizeof(avi))))
		return ret;
	n = anv_cta_vsi(&o->sink, m, vsi);
	if ((ret = send_infoframe(d, o, h->id, NVIF_OUTP_INFOFRAME_V0_VSI, vsi, n)))	/* 0 bytes: none, cleared */
		return ret;
	h->limited = anv_cta_limited(&o->sink, m);
	return 0;
}

/* the HDA pin present with the sink's ELD, on a lit head (HDMI mode or DP, a sink with audio, an HDA SOR) */
static void audio_on(struct anv_disp *d, struct anv_outp *o, int head)
{
	struct {
		struct nvif_outp_hda_eld_v0 v0;
		u8 data[0x60];
	} a = {};
	int n, ret;
	if (!o->hda || !anv_cta_audio(&o->sink) || (o->proto == NVIF_OUTP_V0_PROTO_TMDS && !o->hdmi_on))
		return;
	n = anv_cta_eld(&o->sink, o->proto == NVIF_OUTP_V0_PROTO_DP, o->info.index + 1, a.data, sizeof(a.data));
	if (n <= 0)
		return;
	a.v0.version = 0;
	a.v0.head = head;
	ret = obj_mthd(d, o->token, NVIF_OUTP_V0_HDA_ELD, &a, sizeof(a.v0) + n);
	o->audio = ret == 0;
	if (ret)
		nvkm_warn(&disp_device(d)->disp->engine.subdev, "anv: %s: no audio (ELD refused: %d)\n", o->info.name, ret);
}

/* before the SOR goes back: the ELD withdrawn (the pin not present), HDMI off (InfoFrames and HDMI_CTRL), the sink
 * told the link is not scrambled any more */
static void hdmi_audio_off(struct anv_disp *d, struct anv_outp *o, int head)
{
	if (o->audio) {
		struct nvif_outp_hda_eld_v0 a = { .version = 0, .head = head };
		obj_mthd(d, o->token, NVIF_OUTP_V0_HDA_ELD, &a, sizeof(a));
		o->audio = false;
	}
	if (o->hdmi_on) {
		union nvif_outp_hdmi_args ha = { .v0.version = 0, .v0.head = head, .v0.enable = 0 };
		obj_mthd(d, o->token, NVIF_OUTP_V0_HDMI, &ha, sizeof(ha.v0));
		o->hdmi_on = false;
	}
	if (o->scrambled)
		scdc_config(d, o, false);
	o->hda = false;
}

/* take a head down: the base channel lets go of its surface, then the core detaches the SOR and the head's
 * surface and usage bounds; the SOR goes back to nvkm. Best effort: used on failure paths too. */
static int head_off(struct anv_disp *d, struct anv_head *h, struct anv_outp *o)
{
	int ret = 0, r;

	if (h->base.live && chan_begin(d, &h->base, 16) == 0) {
		chan_mthd(&h->base, NV907C_SET_CONTEXT_DMAS_ISO(0), 0);
		base_update(d, h);
		ret = chan_idle(d, &h->base);
	}
	if (d->core.live && (r = chan_begin(d, &d->core, 32)) == 0) {
		if (o && o->or >= 0)
			chan_mthd(&d->core, NV907D_SOR_SET_CONTROL(o->or),
				  NVVAL(NV907D, SOR_SET_CONTROL, OWNER_MASK, 0) |
				  NVVAL(NV907D, SOR_SET_CONTROL, PROTOCOL, 0));
		chan_mthd(&d->core, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(h->id), 0);
		chan_mthd(&d->core, NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS(h->id),
			  NVDEF(NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, USABLE, FALSE));
		chan_mthd(&d->core, NV907D_HEAD_SET_OVERLAY_USAGE_BOUNDS(h->id),
			  NVDEF(NV907D, HEAD_SET_OVERLAY_USAGE_BOUNDS, USABLE, FALSE));
		r = core_update(d);
		ret = ret ? ret : r;
	} else if (d->core.live) {
		ret = ret ? ret : r;
	}
	if (o) {
		hdmi_audio_off(d, o, h->id);
		outp_release(d, o);
		o->or = -1;
	}
	h->lit = false;
	h->output = -1;
	h->flip_done = h->flip_seq;
	return ret;
}

/* ---- the output LUT ----
 * 907D/917D HEAD_SET_OUTPUT_LUT in INTERPOLATE_1025_UNITY_RANGE mode: 1025 entries of { R, G, B, unused } 16-bit
 * values, a 14-bit level above 0x6000 with the low 3 bits clear: v16 -> ((v16 >> 2) & ~7) + 0x6000, so black 0x6000
 * and white 0x9ff8 (NVIDIA's open nvkms EVO2 code, MIT, 550.144.03: GammaToEvo and the output LUT it fills for 917D;
 * entry 1024 repeats entry 1023; the low bits are cleared for a hardware bug its comment names). ORIGIN is the buffer's offset in the
 * LUT context DMA in 256-byte units; ours is the head's ISO context DMA (all of VRAM). */
#define LUT_ENTRIES		1025
#define LUT_BYTES		(LUT_ENTRIES * 8)

static inline u16 lut_entry(u16 v) { return ((v >> 2) & ~7) + 0x6000; }

static void lut_fill(struct anv_head *h, struct anv_vbuf *v)
{
	u8 __iomem *m = v->map;
	for (int i = 0; i < LUT_ENTRIES; i++) {
		int k = i < 1024 ? i : 1023;
		u16 r, g, b;
		if (h->gamma) {
			r = h->gamma[k];
			g = h->gamma[1024 + k];
			b = h->gamma[2048 + k];
		} else {
			r = g = b = (u16)((k * 65535 + 511) / 1023);
		}
		if (h->limited) {
			/* limited-range RGB: 0..0xffff onto 16..235 of 255 (16 * 257 .. 235 * 257) */
			r = (u16)(4112 + ((u32)r * (60395 - 4112) + 32767) / 65535);
			g = (u16)(4112 + ((u32)g * (60395 - 4112) + 32767) / 65535);
			b = (u16)(4112 + ((u32)b * (60395 - 4112) + 32767) / 65535);
		}
		iowrite32(lut_entry(r) | (u32)lut_entry(g) << 16, m + i * 8);
		iowrite32(lut_entry(b), m + i * 8 + 4);
	}
	wmb();
}

/* fill the buffer the engine is not reading; it becomes the live one with the next core update */
static int lut_prepare(struct anv_disp *d, struct anv_head *h)
{
	int next = h->lut_live == 0 ? 1 : 0, ret;
	if (!h->lut[next].memory && (ret = vbuf_new(d, LUT_BYTES, &h->lut[next]))) {
		nvkm_warn(&disp_device(d)->disp->engine.subdev, "anv: head %d: no VRAM for its LUT (%d): no gamma\n",
			  h->id, ret);
		return ret;
	}
	lut_fill(h, &h->lut[next]);
	h->lut_live = next;
	return 0;
}

static void core_head_lut(struct anv_chan *c, struct anv_head *h)
{
	if (h->lut_live < 0) {
		chan_mthd(c, NV907D_HEAD_SET_OUTPUT_LUT_LO(h->id), NVDEF(NV907D, HEAD_SET_OUTPUT_LUT_LO, ENABLE, DISABLE));
		return;
	}
	chan_mthd(c, NV907D_HEAD_SET_OUTPUT_LUT_LO(h->id),
		  NVDEF(NV907D, HEAD_SET_OUTPUT_LUT_LO, ENABLE, ENABLE) |
		  NVDEF(NV907D, HEAD_SET_OUTPUT_LUT_LO, MODE, INTERPOLATE_1025_UNITY_RANGE) |
		  NVDEF(NV907D, HEAD_SET_OUTPUT_LUT_LO, NEVER_YIELD_TO_BASE, DISABLE));
	chan_mthd(c, NV907D_HEAD_SET_OUTPUT_LUT_HI(h->id),
		  NVVAL(NV907D, HEAD_SET_OUTPUT_LUT_HI, ORIGIN, (u32)(h->lut[h->lut_live].addr >> 8)));
	chan_mthd(c, NV907D_HEAD_SET_CONTEXT_DMA_LUT(h->id), ANV_HANDLE_ISO);
}

/* a table entry of width bits as 16 bits: v * 0xffff / (2^width - 1), rounded (0 -> 0, all ones -> 0xffff) */
static u32 gamma_to16(u32 v, u32 width)
{
	u64 max = (1ULL << width) - 1;
	return (u32)(((u64)(v & max) * 0xffff + max / 2) / max);
}

/* an IOFramebuffer gamma table (channels x count entries of width bits; one byte each up to 8 bits, else two)
 * resampled linearly to 3 x 1024 16-bit values */
static int gamma_resample(u16 *out, uint32_t channels, uint32_t count, uint32_t width, const void *table)
{
	const u8 *b8 = table;
	const u16 *b16 = table;

	if ((channels != 1 && channels != 3) || count < 2 || count > 4096 || !width || width > 16)
		return -EINVAL;
	for (uint32_t c = 0; c < 3; c++) {
		uint32_t src = channels == 1 ? 0 : c;
		for (uint32_t i = 0; i < 1024; i++) {
			u32 num = i * (count - 1), k = num / 1023, f = num % 1023, k1 = k + 1 < count ? k + 1 : k;
			u32 a = gamma_to16(width <= 8 ? b8[src * count + k] : b16[src * count + k], width);
			u32 z = gamma_to16(width <= 8 ? b8[src * count + k1] : b16[src * count + k1], width);
			out[c * 1024 + i] = (u16)(((u64)a * (1023 - f) + (u64)z * f + 511) / 1023);
		}
	}
	return 0;
}

int anv_disp_gamma(struct anv_device *adev, uint32_t head, uint32_t channels, uint32_t count, uint32_t width,
		   const void *table)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	ret = -EINVAL;
	if (head >= ANV_HEADS || !(h = &d->head[head])->present)
		goto done;
	if (table) {
		u16 *g = h->gamma ? h->gamma : kmalloc_array(3 * 1024, sizeof(u16), GFP_KERNEL);
		if (!g) {
			ret = -ENOMEM;
			goto done;
		}
		h->gamma = g;
		if ((ret = gamma_resample(g, channels, count, width, table)))
			goto done;
	} else {
		kfree(h->gamma);
		h->gamma = NULL;
	}
	ret = 0;
	if (!h->lit || !d->core.live)
		goto done;		/* sent with the next mode set */
	if ((ret = lut_prepare(d, h)) || (ret = chan_begin(d, &d->core, 16)))
		goto done;
	core_head_lut(&d->core, h);
	ret = core_update(d);
done:
	mutex_unlock(&d->mutex);
	return ret;
}

/* ---- the hardware cursor ----
 * The image and its enable: the core channel (917D HEAD_SET_CONTROL_CURSOR: A8R8G8B8, 32/64/128/256 square, hot spot
 * 0 since the position given is the image's corner; HEAD_SET_OFFSET_CURSOR in 256-byte units of the context DMA,
 * HEAD_SET_CONTEXT_DMA_CURSOR), as NVIDIA's open EVO2 code (nvkms, MIT) programs them. The position: the head's
 * cursor channel, a PIO channel (gf119 "curs", class GK104_DISP_CURSOR 0x917a on GM20x; methods as cl507a.h and NVIDIA's
 * open-gpu-doc cl917a.h, MIT: SET_CURSOR_HOT_SPOT_POINT_OUT 0x84, signed 16-bit X 15:0 and Y 31:16, then UPDATE 0x80
 * without core interlock), written straight into its BAR0 area: no push buffer, no wait. */
static u32 curs_size_field(u32 n)
{
	return n == 32 ? NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W32_H32 : n == 64 ? NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W64_H64 :
	       n == 128 ? NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W128_H128 : NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W256_H256;
}

static bool cursor_on(const struct anv_head *h) { return h->curs_visible && h->curs_size && h->curs_live >= 0; }

static void core_head_cursor(struct anv_chan *c, struct anv_head *h)
{
	if (!cursor_on(h)) {
		chan_mthd(c, NV917D_HEAD_SET_CONTROL_CURSOR(h->id),
			  NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE, DISABLE) |
			  NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, FORMAT, A8R8G8B8));
		chan_mthd(c, NV917D_HEAD_SET_CONTEXT_DMA_CURSOR(h->id), 0);
		return;
	}
	chan_mthd(c, NV917D_HEAD_SET_OFFSET_CURSOR(h->id),
		  NVVAL(NV917D, HEAD_SET_OFFSET_CURSOR, ORIGIN, (u32)(h->curs[h->curs_live].addr >> 8)));
	chan_mthd(c, NV917D_HEAD_SET_CONTEXT_DMA_CURSOR(h->id), ANV_HANDLE_ISO);
	chan_mthd(c, NV917D_HEAD_SET_CONTROL_CURSOR(h->id),
		  NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE, ENABLE) |
		  NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, FORMAT, A8R8G8B8) |
		  NVVAL(NV917D, HEAD_SET_CONTROL_CURSOR, SIZE, curs_size_field(h->curs_size)) |
		  NVVAL(NV917D, HEAD_SET_CONTROL_CURSOR, HOT_SPOT_X, 0) |
		  NVVAL(NV917D, HEAD_SET_CONTROL_CURSOR, HOT_SPOT_Y, 0) |
		  (h->curs_premult ? NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, COMPOSITION, PREMULT_ALPHA_BLEND)
				   : NVDEF(NV917D, HEAD_SET_CONTROL_CURSOR, COMPOSITION, ALPHA_BLEND)));
}

/* the CPU copy into the image buffer the engine is not reading (or, after a rebuilt client, into a new one) */
static int cursor_upload(struct anv_disp *d, struct anv_head *h)
{
	int next = h->curs_live == 0 ? 1 : 0, ret;
	if (!h->curs_img || !h->curs_size)
		return 0;
	if (!h->curs[next].memory && (ret = vbuf_new(d, ANV_CURSOR_MAX * ANV_CURSOR_MAX * 4, &h->curs[next])))
		return ret;
	memcpy_toio(h->curs[next].map, h->curs_img, (size_t)h->curs_size * h->curs_size * 4);
	wmb();
	h->curs_live = next;
	return 0;
}

static void cursor_prepare(struct anv_disp *d, struct anv_head *h)
{
	if (h->curs_img && h->curs_live < 0)
		cursor_upload(d, h);
}

static void cursor_move(struct anv_disp *d, struct anv_head *h)
{
	struct nvkm_device *device = disp_device(d);
	s32 x = clamp_t(s32, h->curs_x, -32768, 32767), y = clamp_t(s32, h->curs_y, -32768, 32767);
	if (!h->curs_chan)
		return;
	nvkm_wr32(device, h->curs_user + NV507A_SET_CURSOR_HOT_SPOT_POINT_OUT,
		  NVVAL(NV507A, SET_CURSOR_HOT_SPOT_POINT_OUT, X, (u32)x & 0xffff) |
		  NVVAL(NV507A, SET_CURSOR_HOT_SPOT_POINT_OUT, Y, (u32)y & 0xffff));
	nvkm_wr32(device, h->curs_user + NV507A_UPDATE, NVDEF(NV507A, UPDATE, INTERLOCK_WITH_CORE, DISABLE));
}

static int cursor_chan(struct anv_disp *d, struct anv_head *h)
{
	struct nvkm_device *device = disp_device(d);
	union nvif_disp_chan_args args = {};
	struct nvif_ioctl_map_v0 map = {};
	s32 oclass = user_class(device->disp, 0x7a);
	int ret;

	if (h->curs_chan)
		return 0;
	if (!oclass)
		return -ENODEV;
	args.v0.version = 0;
	args.v0.id = h->id;
	args.v0.pushbuf = 0;		/* a PIO channel */
	if ((ret = obj_new(d, d->disp_token, 0, oclass, &args, sizeof(args.v0), &h->curs_token)))
		return ret;
	if ((ret = disp_ioctl(d, NVIF_IOCTL_V0_MAP, h->curs_token, &map, sizeof(map)))) {
		obj_del(d, &h->curs_token);
		return ret;
	}
	h->curs_user = map.handle - device->func->resource_addr(device, NVKM_BAR0_PRI);
	h->curs_chan = true;
	return 0;
}

int anv_disp_cursor_image(struct anv_device *adev, uint32_t head, const uint32_t *argb, uint32_t w, uint32_t hgt,
			  uint32_t stride, int premult)
{
	struct anv_head *h;
	u32 n, *img;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	ret = -EINVAL;
	if (head >= ANV_HEADS || !(h = &d->head[head])->present || !argb || !w || !hgt || w > ANV_CURSOR_MAX ||
	    hgt > ANV_CURSOR_MAX || stride < w * 4 || stride & 3)
		goto done;
	n = 32;
	while (n < w || n < hgt)
		n *= 2;
	ret = -ENOMEM;
	img = h->curs_img ? h->curs_img : kmalloc_array(ANV_CURSOR_MAX * ANV_CURSOR_MAX, 4, GFP_KERNEL);
	if (!img)
		goto done;
	h->curs_img = img;
	for (u32 y = 0; y < n; y++)
		for (u32 x = 0; x < n; x++)
			img[y * n + x] = x < w && y < hgt ? argb[y * (stride / 4) + x] : 0;	/* transparent pad */
	h->curs_size = n;
	h->curs_premult = premult;
	if ((ret = cursor_upload(d, h)))
		goto done;
	ret = 0;
	if (!h->lit || !h->curs_visible || !d->core.live)
		goto done;		/* shown with the next mode set or when it becomes visible */
	if ((ret = chan_begin(d, &d->core, 16)))
		goto done;
	core_head_cursor(&d->core, h);
	ret = core_update(d);
	if (!ret)
		h->curs_shown = cursor_on(h);
done:
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_cursor_set(struct anv_device *adev, uint32_t head, int32_t x, int32_t y, int visible)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	ret = -EINVAL;
	if (head >= ANV_HEADS || !(h = &d->head[head])->present)
		goto done;
	h->curs_x = x;
	h->curs_y = y;
	h->curs_visible = visible;
	ret = 0;
	if (!h->lit)
		goto done;		/* the cursor channel and the core state come with the next mode set */
	if ((ret = cursor_chan(d, h)))
		goto done;
	cursor_move(d, h);
	if (cursor_on(h) == h->curs_shown || !d->core.live)
		goto done;
	/* shown or hidden: one core update, after the position so it appears where it belongs */
	if ((ret = chan_begin(d, &d->core, 16)))
		goto done;
	core_head_cursor(&d->core, h);
	ret = core_update(d);
	if (!ret)
		h->curs_shown = cursor_on(h);
done:
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_debug_head(struct anv_device *adev, uint32_t head, struct anv_disp_head_debug *o)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	memset(o, 0, sizeof(*o));
	if (!d)
		return ret;
	ret = -EINVAL;
	if (head < ANV_HEADS && (h = &d->head[head])->present) {
		if (h->lut_live >= 0) {
			o->lut = (const void __force *)h->lut[h->lut_live].map;
			o->lut_vram = h->lut[h->lut_live].addr;
		}
		if (h->curs_live >= 0) {
			o->cursor = (const void __force *)h->curs[h->curs_live].map;
			o->cursor_vram = h->curs[h->curs_live].addr;
		}
		o->cursor_size = h->curs_size;
		o->cursor_chid = h->curs_chan ? (int)((h->curs_user - 0x640000) / 0x1000) : -1;
		o->cursor_shown = h->curs_shown;
		o->sor = -1;
		if (h->lit && outp_get(d, h->output)) {
			struct anv_outp *op = outp_get(d, h->output);
			o->sor = op->or;
			o->hdmi = op->hdmi_on;
			o->audio = op->audio;
			o->scrambled = op->scrambled;
		}
		o->limited = h->limited;
		ret = 0;
	}
	mutex_unlock(&d->mutex);
	return ret;
}

static int surf_ok(const struct anv_surface *s)
{
	struct anv_disp_surf *p = s ? s->priv : NULL;
	return p && !p->dead && s->format <= 1 && s->pitch >= s->width * 4 && !(s->pitch & 0xff) && !(s->vram & 0xff);
}

int anv_disp_modeset(struct anv_device *adev, uint32_t head, uint32_t output, const struct anv_mode *mode,
		     const struct anv_surface *s)
{
	union nvif_outp_acquire_args aa = {};
	struct anv_head *h;
	struct anv_outp *o;
	struct nvkm_disp *disp;
	u8 nr = 0, bw = 0;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	disp = disp_device(d)->disp;
	ret = -EINVAL;
	if (head >= ANV_HEADS || !(h = &d->head[head])->present || !(o = outp_get(d, output)) ||
	    !(o->info.heads & BIT(head)) || !surf_ok(s) || s->width != mode->h_active || s->height != mode->v_active)
		goto done;
	if ((ret = outp_mode_valid(d, o, mode)))
		goto done;

	/* a head shows one output, an output is on one head: take down whatever is in the way */
	if (h->lit)
		head_off(d, h, outp_get(d, h->output));
	if (o->head >= 0 && d->head[o->head].lit)
		head_off(d, &d->head[o->head], o);

	if (!d->core.live && (ret = chan_new(d, &d->core, user_class(disp, 0x7d), 0)))
		goto done;
	if (!h->base.live && (ret = chan_new(d, &h->base, user_class(disp, 0x7c), head)))
		goto done;

	aa.v0.version = 0;
	aa.v0.type = NVIF_OUTP_ACQUIRE_V0_SOR;
	/* an SOR with an HDA pin for a sink with audio (nvkm falls back to one without if none is free) */
	aa.v0.sor.hda = anv_cta_audio(&o->sink) && (o->proto == NVIF_OUTP_V0_PROTO_DP || o->sink.hdmi);
	if ((ret = obj_mthd(d, o->token, NVIF_OUTP_V0_ACQUIRE, &aa, sizeof(aa.v0))))
		goto done;
	o->or = aa.v0.or;
	o->link = aa.v0.link;
	o->hda = aa.v0.sor.hda && o->outp->ior && o->outp->ior->hda;
	/* HDMI before the core update: nvkm's supervisor picks the TMDS clock divider from what this sets */
	if ((ret = hdmi_on(d, o, h, mode)))
		goto fail;

	if (o->proto == NVIF_OUTP_V0_PROTO_DP) {
		if ((ret = dp_caps(d, o)) || (ret = dp_pick(o, mode, &nr, &bw)) || (ret = dp_train(d, o, nr, bw))) {
			outp_release(d, o);
			o->or = -1;
			goto done;
		}
	}

	/* the head's output LUT (identity until a table is set) and its cursor come back with every mode set */
	lut_prepare(d, h);
	cursor_prepare(d, h);
	if ((ret = chan_begin(d, &d->core, 128)))
		goto fail;
	core_head_mode(&d->core, head, o, mode);
	core_head_surface(&d->core, head, s);
	core_head_lut(&d->core, h);
	core_head_cursor(&d->core, h);
	if ((ret = core_update(d)))
		goto fail;
	h->curs_shown = cursor_on(h);

	if ((ret = chan_begin(d, &h->base, 32)))
		goto fail;
	base_surface(&h->base, s);
	chan_mthd(&h->base, NV907C_SET_PRESENT_CONTROL,
		  NVDEF(NV907C, SET_PRESENT_CONTROL, BEGIN_MODE, NON_TEARING) |
		  NVVAL(NV907C, SET_PRESENT_CONTROL, MIN_PRESENT_INTERVAL, 0) |
		  NVDEF(NV907C, SET_PRESENT_CONTROL, TIMESTAMP_MODE, DISABLE));
	/* the head's LUTs are the core channel's (as NVIDIA's EVO2 code programs 917C) */
	chan_mthd(&h->base, NV907C_SET_BASE_LUT_LO, NVDEF(NV907C, SET_BASE_LUT_LO, ENABLE, USE_CORE_LUT));
	chan_mthd(&h->base, NV907C_SET_OUTPUT_LUT_LO, NVDEF(NV907C, SET_OUTPUT_LUT_LO, ENABLE, USE_CORE_LUT));
	base_update(d, h);
	if ((ret = chan_idle(d, &h->base)) || (ret = disp_wait(ANV_WAIT_MS, base_latched(h))))
		goto fail;

	h->lit = true;
	h->output = output;
	h->mode = *mode;
	h->surf = *s;
	audio_on(d, o, head);
	if (o->scrambled) {
		u8 st = 0;
		struct i2c_adapter *adap = outp_ddc(o);
		if (adap && !scdc_read(adap, ANV_SCDC_SCRAMBLER_STATUS, &st) && !(st & 1))
			nvkm_warn(&disp->engine.subdev, "anv: %s: the sink does not report the scrambled link yet\n",
				  o->info.name);
	}
	/* a cursor recorded while the head was dark: its position (the core state went with the mode) */
	if ((h->curs_size || h->curs_visible) && cursor_chan(d, h) == 0)
		cursor_move(d, h);
	h->flip_done = h->flip_seq;
	o->head = head;
	ret = 0;
	goto done;
fail:
	head_off(d, h, o);
done:
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_flip(struct anv_device *adev, uint32_t head, const struct anv_surface *s, uint64_t *seq)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	ret = -EINVAL;
	if (head >= ANV_HEADS || !(h = &d->head[head])->lit || !surf_ok(s) || s->width != h->surf.width ||
	    s->height != h->surf.height || s->format != h->surf.format)
		goto done;
	/* one flip in flight per head */
	if (h->flip_done != h->flip_seq) {
		if (!base_latched(h)) {
			ret = -EBUSY;
			goto done;
		}
		h->flip_done = h->flip_seq;
	}
	if ((ret = chan_begin(d, &h->base, 32)))
		goto done;
	base_surface(&h->base, s);
	base_update(d, h);
	h->surf = *s;
	*seq = h->flip_seq;
	ret = 0;
done:
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_flip_done(struct anv_device *adev, uint32_t head, uint64_t seq)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	if (head >= ANV_HEADS) {
		ret = -EINVAL;
	} else {
		h = &d->head[head];
		if (seq > h->flip_done && h->flip_done != h->flip_seq && base_latched(h))
			h->flip_done = h->flip_seq;
		ret = seq <= h->flip_done;
	}
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_off(struct anv_device *adev, uint32_t head)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	if (head >= ANV_HEADS || !d->head[head].present)
		ret = -EINVAL;
	else if (!(h = &d->head[head])->lit)
		ret = 0;
	else
		ret = head_off(d, h, outp_get(d, h->output));
	mutex_unlock(&d->mutex);
	return ret;
}

int anv_disp_set_callbacks(struct anv_device *adev, anv_vblank_fn *vblank, anv_hotplug_fn *hotplug, void *arg)
{
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);
	if (!d)
		return ret;
	WRITE_ONCE(d->cb_arg, arg);
	WRITE_ONCE(d->vblank_fn, vblank);
	WRITE_ONCE(d->hotplug_fn, hotplug);
	mutex_unlock(&d->mutex);
	return 0;
}

int anv_disp_vblank_enable(struct anv_device *adev, uint32_t head, int on)
{
	struct anv_head *h;
	int ret;
	struct anv_disp *d = disp_get(adev, &ret);

	if (!d)
		return ret;
	if (head >= ANV_HEADS || !(h = &d->head[head])->present) {
		ret = -EINVAL;
		goto done;
	}
	if (!h->vblank_added) {
		nvkm_event_ntfy_add(&disp_device(d)->disp->vblank, head, NVKM_DISP_HEAD_EVENT_VBLANK, false,
				    vblank_ntfy, &h->vblank);
		h->vblank_added = true;
	}
	if (on && !h->vblank_on)
		nvkm_event_ntfy_allow(&h->vblank);
	else if (!on && h->vblank_on)
		nvkm_event_ntfy_block(&h->vblank);
	h->vblank_on = on;
	ret = 0;
done:
	mutex_unlock(&d->mutex);
	return ret;
}
