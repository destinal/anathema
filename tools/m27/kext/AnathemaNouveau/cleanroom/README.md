# Clean-room headers

nouveau files that carry no licence notice upstream (Linux default GPL-2.0, listed in `../upstream/EXCLUDED.tsv`)
are never imported, read or consulted. Where an MIT file includes one, a replacement lives here at the same
relative path (`include/...` for nouveau's `include/`, `nvkm/...` for `nvkm/`). Each was written only from how the
MIT files in `../upstream/` use it: the members they access and the types those accesses imply, the functions they
call or define, the macros they expand. Each starts with the SPDX MIT line and the clean-room statement.

Only what the milestone-1 build needs is here, and several are subsets: a header needed only for a layout the C
files define themselves, or for declarations of units not built yet, is smaller than the original. Extend them the
same way (from MIT uses only) when units are added.

The build puts `cleanroom/include/nvkm`, `cleanroom/include`, `cleanroom/nvkm`, `cleanroom` after the shim and
before the upstream include directories, plus `cleanroom/nvkm/<dir of the source>` for quoted includes such as
`#include "vmm.h"` from `nvkm/subdev/mmu/*.c`.

| File | Derived from (MIT users) |
|---|---|
| `include/nvkm/core/oclass.h` | core/object.c (nvkm_object_ctor reads client/engine/handle/object/base.func), core/ioctl.c (oclass.ctor(&oclass, data, size, &object), base.minver/maxver/oclass), core/client.c (designated initialiser of nvkm_sclass, oclass->base.ctor), engine/dma/base.c (positional nvkm_sclass initialiser { minver, maxver, oclass, func, ctor }; engn holds a const nvkm_sclass *), engine/device/user.c and engine/disp/chan.c (priv holds a const nvkm_device_oclass *, parent an nvkm_object *), engine/fifo/base.c (engn compared with a member of a const table), core/oproxy.c, core/uevent.c |
| `include/nvkm/core/falcon.h` | subdev/pmu.h, fsp.h, sec2.h, nvdec.h, nvenc.h (embed struct nvkm_falcon, which the MIT engine/falcon.h defines, so it is included); subdev/fb.h + fb/base.c (embedded nvkm_falcon_fw, .fw.img, nvkm_falcon_fw_dtor); devinit/gm200.c (nvkm_falcon_reset); nvkm/falcon/base.c (enum nvkm_falcon_mem and its names, the PIO table's min/max/wr_init/wr/rd_init/rd and the DMA table's init/xfer/done as called, the nvkm_falcon_* definitions); falcon/fw.c (the nvkm_falcon_fw members and fw func calls signature/reset/setup/load/boot, the nvkm_falcon_fw_* definitions); falcon/gm200.c, v1.c, ga102.c (the chip helpers, PIO/DMA initialisers, FLCN_ERRON as an expression); falcon/qmgr.h, cmdq.c, msgq.c, qmgr.c (the queue API, nvkm_falcon_qmgr_callback from seq->callback(seq->priv, hdr), FLCN_PRINTK's arguments from FLCNQ_PRINTK, the command/message header members); acr/gm200.c (load_bld); pmu/gm200.c, gsp/ga102.c, sec2/ga102.c (helpers named in falcon tables); sec2/gp102.c, falcon/ga100.c (FLCN_DBG/ERR formats carry no newline). The command/message header's field order and widths and the rewind unit id 0 are checked against NVIDIA's MIT nvgpu `include/nvgpu/flcnif_cmn.h` (struct pmu_hdr, NV_FLCN_UNIT_ID_REWIND) |
| `nvkm/subdev/acr/priv.h` | acr/base.c (nvkm_acr_new_ and nvkm_firmware_load's use of the fwif lists: version/load/func; acr->func->init/wpr_check/wpr_layout/wpr_alloc/wpr_build/wpr_patch/wpr_parse, bootstrap_falcons as a 64-bit mask; nvkm_acr_hsfw's fw, falcon_id over NVKM_ACR_HSF_PMU/SEC2/GSP, boot_mbox0, intr_clear, head; nvkm_acr_lsf's func, falcon, id, head; nvkm_acr_hsfw_boot); acr/gm200.c (the gm200_acr_* definitions; the positional nvkm_acr_hsf_fwif initialisers { version, ctor, falcon fw func, falcon id, boot mbox0, intr clear }, the ctor called as ->load(acr, bl, fw, name, ver, fwif)); gm20b.c, gp102.c, gp108.c, gv100.c, tu102.c, ga100.c, ga102.c (.ahesasc, .asb, the other chips' shared names); acr/lsfw.c (nvkm_acr_lsfw_add/_del/_del_all) |
| `include/nvfw/acr.h` | nvfw/acr.c (every dump's signature and the members it prints, in order: wpr_header and _v1, wpr_generic_header, wpr_header_v2 {hdr, wpr}, lsb_header/_v1 (a tail), lsb_header_tail, lsb_header_v2, flcn_acr_desc and _v1 with regions and vpr_desc); acr/gm200.c (wpr_header's initialiser, WPR_HEADER_V0_FALCON_ID_INVALID as the terminating id, WPR_HEADER_V0_STATUS_COPY, lsb_header.signature sized like the 76-byte *_sig.bin, flcn_acr_desc at the image's data base); acr/gp102.c, tu102.c, ga102.c (the v1/v2 names, WPR_GENERIC_HEADER_ID_*). The GM20x binary layouts the signed ACR reads (WPR header, LSB header with the 76-byte lsf_ucode_desc, ACR descriptor with its 0x200-byte reserved area) are checked against NVIDIA's MIT nvgpu `include/nvgpu/acr/acr_lsfm.h` and asserted at compile time; lsb_header_v2's layout is not established (GA10x, not built; only the dump uses it) |
| `include/nvkm/subdev/gsp.h` (subset) | core/layout.h (nvkm_gsp held by pointer); acr/base.c (a struct nvkm_falcon member, &device->gsp->falcon, for GA10x's GSP images); engine/disp.h, subdev/mmu.h, engine/fifo.h (embed nvkm_gsp_client/device/object/event); subdev/mmu/vmm.c, engine/disp/outp.c, engine/disp/uconn.c (rm.client.gsp tested as "owned by GSP-RM"); bus/gf100.c, devinit/gm107.c, fuse/gm107.c, gpio/gk104.c, i2c/gm200.c, instmem/nv50.c, privring/gm200.c, top/gk104.c (nvkm_gsp_rm(device->gsp) as a boolean). No GSP-RM interface is declared |
| `include/nvkm/subdev/fault.h` (subset) | core/layout.h (nvkm_fault held by pointer), engine/device/priv.h (includes it), engine/device/user.c (device->fault->user is a struct nvkm_device_oclass), subdev/fault/ sources (fault->func, fault->subdev); struct nvkm_fault_data from engine/fifo/gm107.c, gf100.c, gp100.c and subdev/fault/gv100.c, tu102.c (the fields they fill: 64-bit inst/addr/time, byte-sized engine/valid/gpc/hub/access/client/reason) and gf100_fifo_mmu_fault_recover/nvkm_fifo_fault (what they read) |
| `nvkm/engine/fifo/runl.h` | engine/fifo/runl.c (the functions it defines; the members nvkm_runl_new initialises and nvkm_runl_rc/_del/_add walk; nvkm_engn's members set by nvkm_runl_add); chan.c, cgrp.c, uchan.c, base.c (runl->mutex/changed/chan_nr/cgrp_nr/chid/engns; engn->func->bind/ctor/ctor2/ramht_add/ramht_del/chsw; nvkm_runl_find_engn; NVKM_CHAN_EVENT_ERRORED on chid->event); nv50.c (runl->mem/offset/func->size, nvkm_runl_first, nvkm_runl_foreach_cgrp, update/wait returning int); gf100.c, gk104.c, gk110.c, gm107.c, gv100.c, tu102.c, ga100.c (the nvkm_runl_func/nvkm_engn_func initialisers and the signatures of the functions in them; runl->runq[] filled up to ARRAY_SIZE; runl->inth, nonstall.vector/inth, chan, doorbell; engn->fault); cgrp.h and runq.h (RUNL_PRINT's argument order, as RUNQ_PRINT's) |
| `nvkm/subdev/mmu/vmm.h` | subdev/mmu/vmm.c (walker internals: nvkm_vmm_pt, per-entry state bytes, PDE_SPARSE/INVALID, PFN bits, nvkm_vmm_in_managed_range, its exported functions, VMM_TRACE/DEBUG); vmmgf100.c, vmmgk104.c, vmmgm200.c (positional desc/page initialisers, nvkm_vmm_func members, VMM_WO064/FO064/SPAM, VMM_MAP_ITER_*, shared gf100/gk104/gm200 functions and tables); mmu/gf100.c and gm200.c (vmm constructors); vmmgp100.c (PFN bit uses, 128-bit write forms); vmmnv41.c, vmmnv44.c (32-bit write forms, ITER_DMA); vmmnv04.c (nv04_vmm_* signatures); engine/dma/usernv04.c (vmm->pd->pt[0]->memory) |
| `nvkm/subdev/mmu/mem.h` | mmu/mem.c and memgf100.c (definitions), mmu/gf100.c, gm200.c, nv04.c, nv50.c (mmu_func.mem vram/umap slots), memnv04.c and memnv50.c (signatures), umem.c (calls nvkm_mem_new_type and nvkm_mem_map_host) |
| `nvkm/subdev/mmu/ummu.h` (subset) | mmu/base.c (mmu->user.ctor = nvkm_ummu_new, a nvkm_device_oclass constructor). ummu.c itself is not built (glue/stubs.c) |
| `include/nvif/if000a.h` | mmu/mem.c (nvif_mem_ram_vn is empty; v0 has version, dma_addr_t *dma, struct scatterlist *sgl) |
| `include/nvif/if000d.h` | mmu/vmmnv04.c (nv04_vmm_vn and nv04_vmm_map_vn, both empty) |
| `include/nvif/if500d.h` | mmu/vmmnv50.c and memnv50.c (nv50_vmm_map_vn/v0: ro, priv, kind, comp); mmu/base.c includes it |
| `include/nvif/if900b.h` | mmu/memgf100.c (gf100_mem_vn/v0.contig, gf100_mem_map_vn/v0.ro, kind) |
| `include/nvif/if900d.h` | mmu/vmmgf100.c, memgf100.c, engine/fifo/gk104.c, engine/gr/gf100.c (gf100_vmm_map_vn/v0: vol, ro, priv, kind) |
| `include/nvif/ifb00d.h` | mmu/vmmgm200.c (gm200_vmm_vn/v0.bigpage) |

Choices the uses do not pin down (they are internal to nvkm, not an interface to anything outside it): in runl.h the
order of members, runq[] holding 8 entries, the message prefixes of RUNL_PRINT/ENGN_PRINT and
NVKM_CHAN_EVENT_ERRORED = bit 0 (an event bit, only compared with itself); in fault.h the widths of
nvkm_fault_data's small fields. In vmm.h: the
`VMM_MAP_ITER_*` iterators in vmm.h are an own design (a chain of contiguous chunks; the writer gets the longest
run that fits); `nvkm_vmm_func.page` has 8 entries; the vmm per-entry state byte uses bits 0-5 as the small-page
count, 0x40 valid, 0x80 sparse; the PFN encoding puts the byte address from bit 12 up and V/W/A/VRAM in bits 0-3
(not matched to any userspace SVM ABI); the nvif argument structures start with `__u8 version` and pad as chosen
here (they are only filled by our own callers).

`nvkm/subdev/mmu/umem.h` is not needed: `mmu/umem.c` (the NVIF user-memory class) is not built. The one nvkm
function from it that built code calls, `nvkm_umem_search` (display DMA channels look up their push buffer by
handle), is answered by the display client in `glue/anv_disp.c` from the memory it registered itself.

`nvkm/subdev/mmu/uvmm.h` is not needed either: `mmu/uvmm.c` (the NVIF user-VMM class) is not built. The fifo's
channel class finds a channel's VMM with `nvkm_uvmm_search` (declared in the MIT `include/nvkm/subdev/mmu.h`), which
the GPU user client in `glue/anv_gpu.c` answers from the VMMs it made itself.

Not written because nothing built needs them yet: `include/nvif/if0008.h`,
`if000b.h`, `if000c.h`, `if500b.h`, `ifc00d.h`, `include/nvif/{mem,mmu,vmm,user,timer,disp,fifo,clb069,push*}.h`,
`nvkm/subdev/fault/priv.h`, `include/nvfw/{pmu,sec2}.h` (the GM20x PMU runs no firmware of its own; SEC2 is GP10x+).

Besides the MIT users, two MIT sources from NVIDIA itself were read for binary layouts that a falcon's firmware sees and
that no nvkm user pins down field by field: the Tegra nvgpu driver's `include/nvgpu/acr/acr_lsfm.h` (L4T 4.9 tree) and
`include/nvgpu/flcnif_cmn.h` (L4T 5.10 tree), each with NVIDIA's MIT notice. Nothing was copied from them; the
structures here keep nouveau's names.
