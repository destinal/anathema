/* SPDX-License-Identifier: MIT */
/*
 * anv.h: the plain-C interface the AnathemaNouveau kext calls into nvkm with. Everything else in anv-nvkm.o (nvkm
 * and the Linux API shim) is internal; this header and src/os/mk.h are the only contact points. It includes no
 * Linux and no Apple header, so both the kext (C++) and nvkm's side can use it.
 *
 * Lifetime: anv_device_create (maps BAR0, identifies the chip, runs the subdev constructors) -> anv_device_init
 * (POST check, then every subdev's oneinit/init: VBIOS, memory, display...) -> [interrupts via anv_irq or the
 * handler registered with mk_irq_attach] -> anv_device_fini -> anv_device_destroy. Calls must come from a thread
 * that can block; never from a primary interrupt.
 */
#ifndef ANV_H
#define ANV_H
#include <stdint.h>
#include <stddef.h>
#include "../src/os/mk.h"

#ifdef __cplusplus
extern "C" {
#endif

/* What the kext knows about the GPU's PCI function. BARs by PCI BAR index (a 64-bit BAR takes two indices; its
 * second entry stays zero). nvkm uses BAR0 (registers), the next BAR (VRAM aperture) and the one after (instance
 * memory aperture). */
struct anv_pci_desc {
	mk_pci *pci;			/* config space and interrupt (mk_pci_read/write, mk_irq_attach) */
	uint32_t domain;
	uint8_t bus, dev, fn;
	struct {
		uint64_t phys;		/* 0: not present */
		uint64_t size;
		int is64;		/* 64-bit memory BAR */
		int prefetch;
	} bar[6];
	int msi;			/* the interrupt arrives as MSI (nvkm then rearms it after each interrupt) */
	const char *cfg;		/* nvkm config options ("NvMSI=0,NvForcePost=1"), NULL for none */
	const char *dbg;		/* nvkm debug levels ("info", "debug", "trace", or "bios=trace,disp=debug") */
};

struct anv_device;

/* 0 or a negative errno. On success *out is the device; on failure nothing is left allocated. */
int anv_device_create(const struct anv_pci_desc *desc, struct anv_device **out);
/* Bring up every constructed subdev and engine (nvkm_device_init). 0 or a negative errno; on failure the device
 * stays constructed (fini/destroy still work) and anv_device_info tells how far it got. */
int anv_device_init(struct anv_device *dev);
/* suspend: 0 power off (driver unload), 1 suspend */
int anv_device_fini(struct anv_device *dev, int suspend);
void anv_device_destroy(struct anv_device **dev);
/* Run nvkm's interrupt handler (for a kext that dispatches the interrupt itself rather than through the handler
 * nvkm registered with mk_irq_attach). 1 if the GPU had raised it. */
int anv_irq(struct anv_device *dev);

#define ANV_UNIT_MAX 40
struct anv_info {
	uint32_t chipset;		/* e.g. 0x124 */
	uint8_t chiprev;
	uint32_t boot0;			/* PMC_BOOT_0 as read at create */
	uint32_t crystal_khz;
	const char *chip_name;		/* "GM204" */
	uint64_t vram_size;		/* bytes; 0 until fb has initialised */
	int vram_type;			/* nvkm's enum nvkm_ram_type; -1 unknown */
	int inited;			/* anv_device_init succeeded */
	int init_error;			/* the last anv_device_init result */
	unsigned int units;		/* entries in unit[] */
	struct {
		char name[16];		/* nvkm's name: "bios", "disp", ... */
		int oneinit_done;	/* its one-time init has run */
	} unit[ANV_UNIT_MAX];		/* subdevs and engines that were constructed, in nvkm's init order */
};
int anv_device_info(struct anv_device *dev, struct anv_info *info);

/* Register access for the kext's own diagnostics (traces, the VFIO comparison). */
uint32_t anv_rd32(struct anv_device *dev, uint32_t addr);
void anv_wr32(struct anv_device *dev, uint32_t addr, uint32_t val);

#ifdef __cplusplus
}
#endif
#endif
