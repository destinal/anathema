/* SPDX-License-Identifier: MIT */
/*
 * Stand-ins for nvkm functions whose upstream definitions live in units milestone 1 does not build (therm, the
 * falcon library, GSP-RM). Each is only reached through a subdev pointer that is NULL on this build, or is a no-op
 * by nature here; each says what it stands in for. When the real unit is added to build/nvkm-sources.mk, delete
 * its stand-ins here (the link then fails loudly on a duplicate otherwise).
 */
#include <core/device.h>
#include <core/subdev.h>
#include <subdev/therm.h>
#include <subdev/fb.h>
#include <subdev/pmu.h>
#include <subdev/clk.h>

/* subdev/therm/base.c: nvkm_device_init/fini call these with device->therm, which is NULL without therm; the
 * real ones return at once for a NULL therm too */
void nvkm_therm_clkgate_enable(struct nvkm_therm *therm) { (void)therm; }
void nvkm_therm_clkgate_fini(struct nvkm_therm *therm, bool suspend) { (void)therm; (void)suspend; }

/* nvkm/falcon/base.c: only reached by gm200_devinit_post through device->pmu, which is NULL without pmu (a card
 * that needs POSTing then fails earlier with a clear error) */
int nvkm_falcon_reset(struct nvkm_falcon *falcon) { (void)falcon; return -ENODEV; }

/* nvkm/falcon/fw.c: fb's destructor frees its VPR scrubber image, which only GP102+ load; nothing to free here */
void nvkm_falcon_fw_dtor(struct nvkm_falcon_fw *fw) { (void)fw; }

/* subdev/mmu/ummu.c: the user-visible MMU class (NVIF mmu objects for a DRM client). There are no such clients on
 * this build: creating one fails. */
#include "../cleanroom/nvkm/subdev/mmu/ummu.h"
int nvkm_ummu_new(struct nvkm_device *device, const struct nvkm_oclass *oclass, void *argv, u32 argc,
		  struct nvkm_object **pobject)
{
	(void)device; (void)oclass; (void)argv; (void)argc; (void)pobject;
	return -ENODEV;
}

/* GSP-RM (r535): only reached when vmm->rm.client.gsp is set, which never happens without GSP */
#include "../cleanroom/nvkm/subdev/mmu/vmm.h"
void r535_mmu_vaspace_del(struct nvkm_vmm *vmm) { (void)vmm; }

/* subdev/therm/base.c: fb's init hands therm its clock-gating table; without therm there is nothing to program
 * (the real function also returns at once for a NULL therm) */
void nvkm_therm_clkgate_init(struct nvkm_therm *therm, const struct nvkm_therm_clkgate_pack *p) { (void)therm; (void)p; }

/* subdev/clk/base.c: only memory reclocking (ram calc) reads clocks, and nothing reclocks without clk */
int nvkm_clk_read(struct nvkm_clk *clk, enum nv_clk_src src) { (void)clk; (void)src; return -ENODEV; }
/* subdev/clk/base.c: the device control object's performance-state method (engine/device/ctrl.c), linked in with
 * the device object the display client creates; it returns -ENODEV for a NULL clk before getting here */
int nvkm_clk_ustate(struct nvkm_clk *clk, int req, int pwr) { (void)clk; (void)req; (void)pwr; return -ENODEV; }

/* subdev/pmu/memx.c: the PMU memory-reclocking scripts of ramgk104/ramgt215 (reclocking needs pmu and clk, neither
 * built). memx_init fails, so no script is ever built and the other calls are never reached. */
int nvkm_memx_init(struct nvkm_pmu *pmu, struct nvkm_memx **pmemx) { (void)pmu; *pmemx = NULL; return -ENODEV; }
int nvkm_memx_fini(struct nvkm_memx **pmemx, bool exec) { (void)pmemx; (void)exec; return -ENODEV; }
void nvkm_memx_wr32(struct nvkm_memx *m, u32 addr, u32 data) { (void)m; (void)addr; (void)data; }
void nvkm_memx_wait(struct nvkm_memx *m, u32 addr, u32 mask, u32 data, u32 nsec) { (void)m; (void)addr; (void)mask; (void)data; (void)nsec; }
void nvkm_memx_nsec(struct nvkm_memx *m, u32 nsec) { (void)m; (void)nsec; }
void nvkm_memx_wait_vblank(struct nvkm_memx *m) { (void)m; }
void nvkm_memx_train(struct nvkm_memx *m) { (void)m; }
int nvkm_memx_train_result(struct nvkm_pmu *pmu, u32 *res, int n) { (void)pmu; (void)res; (void)n; return -ENODEV; }
void nvkm_memx_block(struct nvkm_memx *m) { (void)m; }
void nvkm_memx_unblock(struct nvkm_memx *m) { (void)m; }

/* GSP-RM instance memory (r535): nv50_instmem_new only takes this path when nvkm_gsp_rm() is true */
#include <subdev/instmem.h>
#include <subdev/instmem/priv.h>
int r535_instmem_new(const struct nvkm_instmem_func *func, struct nvkm_device *device, enum nvkm_subdev_type type,
		     int inst, struct nvkm_instmem **pimem)
{
	(void)func; (void)device; (void)type; (void)inst; (void)pimem;
	return -ENODEV;
}

/* engine/sw/base.c: the PBDMA interrupt handlers (fifo gf100/nv04) offer a method that faulted to the software
 * engine. sw is not built (its methods serve the DRM side's page-flip events, which our display client does without),
 * so device->sw is NULL: nothing handles the method and the handler reports it, as for any unknown method. */
#include <engine/sw.h>
bool nvkm_sw_mthd(struct nvkm_sw *sw, int chid, int subc, u32 mthd, u32 data)
{
	(void)sw; (void)chid; (void)subc; (void)mthd; (void)data;
	return false;
}
