/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/core/falcon.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: include/nvkm/subdev/pmu.h, fsp.h, sec2.h, nvdec.h, nvenc.h (they include this header and embed
 * struct nvkm_falcon by value: the MIT include/nvkm/engine/falcon.h defines it, so this header includes that one);
 * include/nvkm/subdev/fb.h (embeds struct nvkm_falcon_fw vpr_scrubber; subdev/fb/base.c reads vpr_scrubber.fw.img
 * and calls nvkm_falcon_fw_dtor); subdev/devinit/gm200.c (nvkm_falcon_reset returning an int error);
 * nvkm/falcon/fw.c (the members of struct nvkm_falcon_fw it reads and writes, and their types from the values stored
 * in them; the nvkm_falcon_fw_* definitions and the fw->func->signature/reset/setup/load/boot calls);
 * nvkm/falcon/base.c (enum nvkm_falcon_mem and nvkm_falcon_mem() as a name, the PIO and DMA function tables'
 * members as it calls them: pio->min/max/wr_init/wr/rd_init/rd, dma->init/xfer/done; the definitions of
 * nvkm_falcon_{ctor,dtor,get,put,reset,pio_wr,pio_rd,dma_wr,load_imem,load_dmem,start,riscv_active,
 * intr_retrigger}); nvkm/falcon/gm200.c (the gm200_flcn_* definitions, FLCN_ERR, FLCN_ERRON as an expression,
 * the PIO table initialisers); nvkm/falcon/ga102.c (the DMA table initialiser and the types of its functions);
 * nvkm/falcon/v1.c (nvkm_falcon_v1_*); nvkm/falcon/cmdq.c, msgq.c, qmgr.c, qmgr.h (the queue functions they define,
 * nvkm_falcon_qmgr_callback as seq->callback(seq->priv, hdr) giving an int result, FLCN_PRINTK's argument order
 * from FLCNQ_PRINTK); subdev/acr/gm200.c and ga102.c (nvkm_falcon_fw_ctor_hs, the fw func tables, load_bld);
 * subdev/pmu/gm200.c, subdev/gsp/ga102.c, engine/sec2/ga102.c (falcon func tables naming gm200_flcn_*, gp102_flcn_*,
 * ga102_flcn_*, tu102_flcn_* helpers); engine/sec2/gp102.c and falcon/ga100.c (FLCN_DBG/FLCN_ERR with messages that
 * carry no newline: the macro adds it).
 *
 * Choices the uses do not pin down: the message prefix of FLCN_PRINTK ("<falcon name>:") and FLCNFW_PRINTK
 * ("<falcon name>:<firmware name>:"), the order of the enum (only compared with itself) and the PIO/DMA table
 * member order (only set by designated initialisers).
 */
#ifndef __NVKM_FALCON_H__
#define __NVKM_FALCON_H__
#include <engine/falcon.h>
#include <core/firmware.h>
struct nvkm_vmm;
struct nvkm_vma;
struct nvkm_falcon_fw;

enum nvkm_falcon_mem {
	IMEM,
	DMEM,
	EMEM,
};

static inline const char *
nvkm_falcon_mem(enum nvkm_falcon_mem mem)
{
	switch (mem) {
	case IMEM: return "imem";
	case DMEM: return "dmem";
	case EMEM: return "emem";
	default:
		return "?mem";
	}
}

/* programmed I/O into a falcon memory: min is the granule a transfer length must be a multiple of, max the most
 * one wr/rd call moves */
struct nvkm_falcon_func_pio {
	int min;
	int max;
	void (*wr_init)(struct nvkm_falcon *, u8 port, bool sec, u32 mem_base);
	void (*wr)(struct nvkm_falcon *, u8 port, const u8 *img, int len, u16 tag);
	void (*rd_init)(struct nvkm_falcon *, u8 port, u32 mem_base);
	void (*rd)(struct nvkm_falcon *, u8 port, const u8 *img, int len);
};

/* the falcon's own DMA engine pulling an image into IMEM/DMEM */
struct nvkm_falcon_func_dma {
	int (*init)(struct nvkm_falcon *, u64 dma_addr, int xfer_len, enum nvkm_falcon_mem, bool sec, u32 *cmd);
	void (*xfer)(struct nvkm_falcon *, u32 mem_base, u32 dma_base, u32 cmd);
	bool (*done)(struct nvkm_falcon *);
};

int nvkm_falcon_ctor(const struct nvkm_falcon_func *, struct nvkm_subdev *owner, const char *name, u32 addr,
		     struct nvkm_falcon *);
void nvkm_falcon_dtor(struct nvkm_falcon *);
int nvkm_falcon_reset(struct nvkm_falcon *);
int nvkm_falcon_pio_wr(struct nvkm_falcon *, const u8 *img, u32 img_base, u8 port, enum nvkm_falcon_mem mem_type,
		       u32 mem_base, int len, u16 tag, bool sec);
int nvkm_falcon_pio_rd(struct nvkm_falcon *, u8 port, enum nvkm_falcon_mem type, u32 mem_base, const u8 *img,
		       u32 img_base, int len);
int nvkm_falcon_dma_wr(struct nvkm_falcon *, const u8 *img, u64 dma_addr, u32 dma_base, enum nvkm_falcon_mem mem_type,
		       u32 mem_base, int len, bool sec);
bool nvkm_falcon_riscv_active(struct nvkm_falcon *);
void nvkm_falcon_intr_retrigger(struct nvkm_falcon *);

/* chip helpers that falcon function tables name (nvkm/falcon/gm200.c, gp102.c, tu102.c, ga100.c, ga102.c) */
int gm200_flcn_reset_wait_mem_scrubbing(struct nvkm_falcon *);
int gm200_flcn_disable(struct nvkm_falcon *);
int gm200_flcn_enable(struct nvkm_falcon *);
void gm200_flcn_bind_inst(struct nvkm_falcon *, int target, u64 addr);
int gm200_flcn_bind_stat(struct nvkm_falcon *, bool intr);
extern const struct nvkm_falcon_func_pio gm200_flcn_imem_pio;
extern const struct nvkm_falcon_func_pio gm200_flcn_dmem_pio;
void gm200_flcn_tracepc(struct nvkm_falcon *);

int gp102_flcn_reset_eng(struct nvkm_falcon *);
extern const struct nvkm_falcon_func_pio gp102_flcn_emem_pio;

bool tu102_flcn_riscv_active(struct nvkm_falcon *);

void ga100_flcn_intr_retrigger(struct nvkm_falcon *);

int ga102_flcn_select(struct nvkm_falcon *);
int ga102_flcn_reset_prep(struct nvkm_falcon *);
int ga102_flcn_reset_wait_mem_scrubbing(struct nvkm_falcon *);
extern const struct nvkm_falcon_func_dma ga102_flcn_dma;
bool ga102_flcn_riscv_active(struct nvkm_falcon *);

void nvkm_falcon_v1_load_imem(struct nvkm_falcon *, void *, u32, u32, u16, u8, bool);
void nvkm_falcon_v1_load_dmem(struct nvkm_falcon *, void *, u32, u32, u8);
void nvkm_falcon_v1_start(struct nvkm_falcon *);

/* a falcon microcode image: the firmware blob plus where its parts go and its signatures */
struct nvkm_falcon_fw {
	const struct nvkm_falcon_fw_func {
		int (*signature)(struct nvkm_falcon_fw *, u32 *sig_base_src);
		int (*reset)(struct nvkm_falcon_fw *);
		int (*setup)(struct nvkm_falcon_fw *);
		int (*load)(struct nvkm_falcon_fw *);
		int (*load_bld)(struct nvkm_falcon_fw *);
		int (*boot)(struct nvkm_falcon_fw *, u32 *mbox0, u32 *mbox1, u32 mbox0_ok, u32 irqsclr);
	} *func;
	struct nvkm_firmware fw;

	u8 *sigs;
	u32 sig_size;
	int sig_nr;
	u32 sig_base_prd;
	u32 sig_base_dbg;
	u32 sig_base_img;

	u32 fuse_ver;
	u32 engine_id;
	u32 ucode_id;

	u32 nmem_base_img;
	u32 nmem_base;
	u32 nmem_size;

	u32 imem_base_img;
	u32 imem_base;
	u32 imem_size;

	u32 dmem_base_img;
	u32 dmem_base;
	u32 dmem_size;
	u32 dmem_sign;

	u8 *boot;
	u32 boot_size;
	u32 boot_addr;

	struct nvkm_falcon *falcon;
	struct nvkm_memory *inst;
	struct nvkm_vmm *vmm;
	struct nvkm_vma *vma;
};

int nvkm_falcon_fw_ctor(const struct nvkm_falcon_fw_func *, const char *name, struct nvkm_device *, bool dma,
			const void *src, u32 len, struct nvkm_falcon *, struct nvkm_falcon_fw *);
int nvkm_falcon_fw_ctor_hs(const struct nvkm_falcon_fw_func *, const char *name, struct nvkm_subdev *,
			   const char *bl, const char *img, int ver, struct nvkm_falcon *, struct nvkm_falcon_fw *);
int nvkm_falcon_fw_ctor_hs_v2(const struct nvkm_falcon_fw_func *, const char *name, struct nvkm_subdev *,
			      const char *img, int ver, struct nvkm_falcon *, struct nvkm_falcon_fw *);
int nvkm_falcon_fw_sign(struct nvkm_falcon_fw *, u32 sig_base_img, u32 sig_size, const u8 *sigs, int sig_nr_prd,
			u32 sig_base_prd, int sig_nr_dbg, u32 sig_base_dbg);
int nvkm_falcon_fw_patch(struct nvkm_falcon_fw *);
void nvkm_falcon_fw_dtor(struct nvkm_falcon_fw *);
int nvkm_falcon_fw_oneinit(struct nvkm_falcon_fw *, struct nvkm_falcon *, struct nvkm_vmm *,
			   struct nvkm_memory *inst);
int nvkm_falcon_fw_boot(struct nvkm_falcon_fw *, struct nvkm_subdev *user, bool release, u32 *pmbox0, u32 *pmbox1,
			u32 mbox0_ok, u32 irqsclr);

extern const struct nvkm_falcon_fw_func gm200_flcn_fw;
int gm200_flcn_fw_signature(struct nvkm_falcon_fw *, u32 *sig_base_src);
int gm200_flcn_fw_reset(struct nvkm_falcon_fw *);
int gm200_flcn_fw_load(struct nvkm_falcon_fw *);
int gm200_flcn_fw_boot(struct nvkm_falcon_fw *, u32 *pmbox0, u32 *pmbox1, u32 mbox0_ok, u32 irqsclr);

int ga100_flcn_fw_signature(struct nvkm_falcon_fw *, u32 *sig_base_src);
extern const struct nvkm_falcon_fw_func ga102_flcn_fw;
int ga102_flcn_fw_load(struct nvkm_falcon_fw *);
int ga102_flcn_fw_boot(struct nvkm_falcon_fw *, u32 *pmbox0, u32 *pmbox1, u32 mbox0_ok, u32 irqsclr);

/* message queues between the driver and an RTOS on a falcon (nvkm/falcon/qmgr.c, cmdq.c, msgq.c). The command and
 * message headers: cmdq.c sets unit_id, size, seq_id, ctrl_flags and sizes a rewind command as the header alone;
 * msgq.c reads size and seq_id and takes sizeof the header as the queue's header size; engine/sec2/base.c and
 * subdev/pmu/gm20b.c fill commands as a header followed by unit data. Field widths and order and the rewind unit id
 * (0) are from NVIDIA's MIT nvgpu (include/nvgpu/flcnif_cmn.h: struct pmu_hdr, NV_FLCN_UNIT_ID_REWIND). Only an RTOS on
 * the falcon reads them; GM20x runs none (no PMU firmware), so nothing on this build sends a command. */
struct nvfw_falcon_msg {
	u8 unit_id;
	u8 size;
	u8 ctrl_flags;
	u8 seq_id;
};

#define nvfw_falcon_cmd nvfw_falcon_msg
#define NV_FALCON_CMD_UNIT_ID_REWIND 0x00

struct nvkm_falcon_qmgr;
struct nvkm_falcon_cmdq;
struct nvkm_falcon_msgq;
typedef int (*nvkm_falcon_qmgr_callback)(void *priv, struct nvfw_falcon_msg *);

int nvkm_falcon_qmgr_new(struct nvkm_falcon *, struct nvkm_falcon_qmgr **);
void nvkm_falcon_qmgr_del(struct nvkm_falcon_qmgr **);

int nvkm_falcon_cmdq_new(struct nvkm_falcon_qmgr *, const char *name, struct nvkm_falcon_cmdq **);
void nvkm_falcon_cmdq_del(struct nvkm_falcon_cmdq **);
void nvkm_falcon_cmdq_init(struct nvkm_falcon_cmdq *, u32 index, u32 offset, u32 size);
void nvkm_falcon_cmdq_fini(struct nvkm_falcon_cmdq *);
int nvkm_falcon_cmdq_send(struct nvkm_falcon_cmdq *, struct nvfw_falcon_cmd *, nvkm_falcon_qmgr_callback, void *priv,
			  unsigned long timeout_jiffies);

int nvkm_falcon_msgq_new(struct nvkm_falcon_qmgr *, const char *name, struct nvkm_falcon_msgq **);
void nvkm_falcon_msgq_del(struct nvkm_falcon_msgq **);
void nvkm_falcon_msgq_init(struct nvkm_falcon_msgq *, u32 index, u32 offset, u32 size);
bool nvkm_falcon_msgq_empty(struct nvkm_falcon_msgq *);
int nvkm_falcon_msgq_recv_initmsg(struct nvkm_falcon_msgq *, void *, u32 size);
void nvkm_falcon_msgq_recv(struct nvkm_falcon_msgq *);

/* logging, with the falcon's (and its current user's) debug level; the format carries no newline */
#define FLCN_PRINTK(f,l,p,fmt,a...) ({                                                          \
	struct nvkm_falcon *_flcn = (f);                                                       \
	nvkm_printk___(_flcn->owner, _flcn->user, NV_DBG_##l, p, "%s:"fmt"\n", _flcn->name, ##a); \
})
#define FLCN_DBG(f,fmt,a...) FLCN_PRINTK((f), DEBUG, info, " "fmt, ##a)
#define FLCN_ERR(f,fmt,a...) FLCN_PRINTK((f), ERROR, err, " "fmt, ##a)
#define FLCN_ERRON(f,c,fmt,a...) ({                                                             \
	bool _cond = (c);                                                                      \
	if (_cond)                                                                             \
		FLCN_ERR((f), fmt, ##a);                                                       \
	_cond;                                                                                 \
})

#define FLCNFW_PRINTK(f,l,p,fmt,a...) FLCN_PRINTK((f)->falcon, l, p, "%s: "fmt, (f)->fw.name, ##a)
#define FLCNFW_DBG(f,fmt,a...) FLCNFW_PRINTK((f), DEBUG, info, " "fmt, ##a)
#define FLCNFW_ERR(f,fmt,a...) FLCNFW_PRINTK((f), ERROR, err, " "fmt, ##a)
#endif
