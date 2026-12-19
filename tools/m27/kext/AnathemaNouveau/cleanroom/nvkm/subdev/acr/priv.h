/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for nvkm/subdev/acr/priv.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: subdev/acr/base.c (nvkm_acr_new_ and what it does with the fwif list through nvkm_firmware_load:
 * version/load/func; acr->func->init/wpr_check/wpr_layout/wpr_alloc/wpr_build/wpr_patch/wpr_parse and
 * bootstrap_falcons as a 64-bit mask; struct nvkm_acr_hsfw's members fw (a struct nvkm_falcon_fw, fw.fw.name),
 * falcon_id switched over NVKM_ACR_HSF_PMU/SEC2/GSP, boot_mbox0, intr_clear, head; struct nvkm_acr_lsf's func,
 * falcon, id, head; nvkm_acr_hsfw_boot); subdev/acr/gm200.c (the definitions of gm200_acr_* and the positional
 * initialisers { version, ctor, falcon fw func, falcon id, boot mbox0, intr clear } of nvkm_acr_hsf_fwif, whose ctor
 * nvkm_firmware_load calls as ->load(acr, bl, fw, name, ver, fwif); the members of nvkm_acr_func set there);
 * gm20b.c, gp102.c, gp108.c, gv100.c, tu102.c, ga100.c, ga102.c (the further members .ahesasc and .asb, the other
 * chips' shared functions they name); subdev/acr/lsfw.c (nvkm_acr_lsfw_add/_del/_del_all definitions).
 * Member order inside the structures is our own (they are filled by designated initialisers, except the two
 * positional fwif tables, whose order is the one above).
 */
#ifndef __NVKM_ACR_PRIV_H__
#define __NVKM_ACR_PRIV_H__
#include <subdev/acr.h>
struct lsb_header_tail;
struct flcn_acr_desc_v1;

enum nvkm_acr_hsf_id {
	NVKM_ACR_HSF_PMU,
	NVKM_ACR_HSF_SEC2,
	NVKM_ACR_HSF_GSP,
};

struct nvkm_acr_hsf_fwif {
	int version;
	int (*load)(struct nvkm_acr *, const char *bl, const char *fw, const char *name, int ver,
		    const struct nvkm_acr_hsf_fwif *);
	const struct nvkm_falcon_fw_func *func;

	enum nvkm_acr_hsf_id falcon_id;
	u32 boot_mbox0;
	u32 intr_clear;
};

struct nvkm_acr_func {
	const struct nvkm_acr_hsf_fwif *load;
	const struct nvkm_acr_hsf_fwif *ahesasc;
	const struct nvkm_acr_hsf_fwif *asb;
	const struct nvkm_acr_hsf_fwif *unload;
	int (*wpr_parse)(struct nvkm_acr *);
	u32 (*wpr_layout)(struct nvkm_acr *);
	int (*wpr_alloc)(struct nvkm_acr *, u32 wpr_size);
	int (*wpr_build)(struct nvkm_acr *, struct nvkm_acr_lsf *rtos);
	int (*wpr_patch)(struct nvkm_acr *, s64 adjust);
	void (*wpr_check)(struct nvkm_acr *, u64 *start, u64 *limit);
	int (*init)(struct nvkm_acr *);
	void (*fini)(struct nvkm_acr *);
	u64 bootstrap_falcons;
};

struct nvkm_acr_fwif {
	int version;
	int (*load)(struct nvkm_acr *, int version, const struct nvkm_acr_fwif *);
	const struct nvkm_acr_func *func;
};

int nvkm_acr_new_(const struct nvkm_acr_fwif *, struct nvkm_device *, enum nvkm_subdev_type, int inst,
		  struct nvkm_acr **);
int nvkm_acr_hsfw_boot(struct nvkm_acr *, const char *name);

/* a high-secure image (ACR load/unload, ...) and the falcon it boots on */
struct nvkm_acr_hsfw {
	struct nvkm_falcon_fw fw;

	enum nvkm_acr_hsf_id falcon_id;
	u32 boot_mbox0;
	u32 intr_clear;

	struct list_head head;
};

/* a light-secure falcon the ACR manages */
struct nvkm_acr_lsf {
	const struct nvkm_acr_lsf_func *func;
	struct nvkm_falcon *falcon;
	enum nvkm_acr_lsf_id id;
	struct list_head head;
};

struct nvkm_acr_lsfw *nvkm_acr_lsfw_add(const struct nvkm_acr_lsf_func *, struct nvkm_acr *, struct nvkm_falcon *,
					enum nvkm_acr_lsf_id);
void nvkm_acr_lsfw_del(struct nvkm_acr_lsfw *);
void nvkm_acr_lsfw_del_all(struct nvkm_acr *);

/* gm200.c, shared with the later chips */
extern const struct nvkm_acr_func gm200_acr;
int gm200_acr_nofw(struct nvkm_acr *, int, const struct nvkm_acr_fwif *);
int gm200_acr_init(struct nvkm_acr *);
void gm200_acr_wpr_check(struct nvkm_acr *, u64 *start, u64 *limit);
int gm200_acr_wpr_patch(struct nvkm_acr *, s64 adjust);
void gm200_acr_wpr_build_lsb_tail(struct nvkm_acr_lsfw *, struct lsb_header_tail *);
int gm200_acr_wpr_build(struct nvkm_acr *, struct nvkm_acr_lsf *rtos);
u32 gm200_acr_wpr_layout(struct nvkm_acr *);
int gm200_acr_wpr_parse(struct nvkm_acr *);
int gm200_acr_hsfw_load_bld(struct nvkm_falcon_fw *);
int gm200_acr_hsfw_ctor(struct nvkm_acr *, const char *bl, const char *fw, const char *name, int ver,
			const struct nvkm_acr_hsf_fwif *);
extern const struct nvkm_falcon_fw_func gm200_acr_unload_0;
#endif
