/* SPDX-License-Identifier: MIT */
/*
 * anv.c: the kext-facing API (anv.h) on top of nvkm.
 *
 * The device is built with nvkm's lower-level constructor, nvkm_device_ctor (glue/gm20x_device.c), and our own
 * struct nvkm_device_func, not with nvkm_device_pci_new (engine/device/pci.c). pci.c would need a fuller Linux
 * PCI core (pci_enable_device, driver binding) and carries a large subsystem-id table that only supplies marketing
 * names and two TV-out quirks; what it does that matters is reproduced here: BAR lookup by nvkm's BAR id (with
 * 64-bit BARs taking two slots), the irq number, and the DMA mask from the MMU's address width after construction.
 * The device embeds struct nvkm_device_pci, so subdev/pci and the VBIOS PCI-ROM source still find the pci_dev
 * through device->func->pci().
 */
#include <core/device.h>
#include <core/pci.h>
#include <core/subdev.h>
#include <engine/device/priv.h>
#include <subdev/fb.h>
#include <linux/pci.h>
#include <linux/interrupt.h>
#include "anv_priv.h"

static struct anv_device *anv_from(struct nvkm_device *device)
{
	return container_of(device, struct anv_device, npci.device);
}

static struct nvkm_device_pci *anv_func_pci(struct nvkm_device *device)
{
	return container_of(device, struct nvkm_device_pci, device);
}

/* nvkm's BAR ids in PCI BAR order: BAR0, then the next BAR, then the one after (a 64-bit BAR uses two indices) */
static int anv_bar_index(struct anv_device *adev, enum nvkm_bar_id bar)
{
	int idx = 0;
	if (bar == NVKM_BAR0_PRI)
		return idx;
	idx += adev->desc.bar[idx].is64 ? 2 : 1;
	if (bar == NVKM_BAR1_FB)
		return idx;
	idx += idx < 6 && adev->desc.bar[idx].is64 ? 2 : 1;
	if (bar == NVKM_BAR2_INST)
		return idx < 6 ? idx : -1;
	return -1;
}

static resource_size_t anv_func_resource_addr(struct nvkm_device *device, enum nvkm_bar_id bar)
{
	struct anv_device *adev = anv_from(device);
	int idx = anv_bar_index(adev, bar);
	return idx >= 0 ? adev->desc.bar[idx].phys : 0;
}

static resource_size_t anv_func_resource_size(struct nvkm_device *device, enum nvkm_bar_id bar)
{
	struct anv_device *adev = anv_from(device);
	int idx = anv_bar_index(adev, bar);
	return idx >= 0 && adev->desc.bar[idx].phys ? adev->desc.bar[idx].size : 0;
}

static int anv_func_irq(struct nvkm_device *device)
{
	return anv_from(device)->pdev.irq;
}

/* the struct is freed by anv_device_destroy, not by nvkm_device_del: hand back NULL so nvkm frees nothing */
static void *anv_func_dtor(struct nvkm_device *device)
{
	(void)device;
	return NULL;
}

static const struct nvkm_device_func anv_device_func = {
	.pci = anv_func_pci,
	.dtor = anv_func_dtor,
	.irq = anv_func_irq,
	.resource_addr = anv_func_resource_addr,
	.resource_size = anv_func_resource_size,
	.cpu_coherent = true,
};

int anv_device_create(const struct anv_pci_desc *desc, struct anv_device **out)
{
	struct anv_device *adev;
	struct pci_dev *pdev;
	u64 handle;
	int ret, i, bits;

	*out = NULL;
	if ((ret = lk_sync_init()))
		return ret;
	if (!desc || !desc->pci || !desc->bar[0].phys)
		return -EINVAL;
	if (!(adev = kzalloc(sizeof(*adev), GFP_KERNEL)))
		return -ENOMEM;
	adev->desc = *desc;
	if (desc->cfg)
		strscpy(adev->cfg, desc->cfg);
	if (desc->dbg)
		strscpy(adev->dbg, desc->dbg);

	pdev = &adev->pdev;
	lk_pci_dev_init(pdev, desc->pci, desc->bus, PCI_DEVFN(desc->dev, desc->fn));
	for (i = 0; i < 6; i++) {
		if (!desc->bar[i].phys)
			continue;
		pdev->resource[i].start = desc->bar[i].phys;
		pdev->resource[i].end = desc->bar[i].phys + desc->bar[i].size - 1;
		pdev->resource[i].flags = IORESOURCE_MEM | (desc->bar[i].is64 ? IORESOURCE_MEM_64 : 0) |
					  (desc->bar[i].prefetch ? IORESOURCE_PREFETCH : 0);
	}
	pdev->msi_enabled = desc->msi;
	ret = lk_irq_number(pdev);
	if (ret < 0) {
		kfree(adev);
		return ret;
	}
	pdev->irq = ret;
	pci_set_master(pdev);
	adev->npci.pdev = pdev;

	handle = (u64)desc->domain << 32 | desc->bus << 16 | desc->dev << 8 | desc->fn;
	adev->handle = handle;
	ret = nvkm_device_ctor(&anv_device_func, NULL, &pdev->dev,
			       pci_is_pcie(pdev) ? NVKM_DEVICE_PCIE : NVKM_DEVICE_PCI, handle, NULL,
			       adev->cfg[0] ? adev->cfg : NULL, adev->dbg[0] ? adev->dbg : NULL, &adev->npci.device);
	if (ret) {
		struct nvkm_device *device = &adev->npci.device;
		/* nvkm_device_ctor leaves a half-built device on its list: take it down the normal way. When it failed
		 * before identifying the chip, the interrupt lists nvkm_device_del walks are not set up yet. */
		if (device->func) {
			if (!device->intr.intr.next)
				nvkm_intr_ctor(device);
			nvkm_device_del(&device);
		}
		lk_free_irq(pdev->irq, NULL);
		kfree(adev);
		return ret;
	}
	adev->boot0 = nvkm_rd32(&adev->npci.device, 0x000000);

	/* DMA addressing: what the MMU says the GPU can reach (pci.c does the same) */
	bits = adev->npci.device.mmu ? adev->npci.device.mmu->dma_bits : 32;
	dma_set_mask_and_coherent(&pdev->dev, DMA_BIT_MASK(bits));

	*out = adev;
	return 0;
}

int anv_regsafe_check(struct nvkm_device *device);

int anv_device_init(struct anv_device *adev)
{
	struct nvkm_device *device = &adev->npci.device;
	int ret = anv_regsafe_check(device);

	if (!ret)
		ret = nvkm_device_init(device);
	/* every FBPA's memory size read as 0 (a PRI error, glue/anv_regsafe.c) leaves nvkm with no VRAM, which it does
	 * not treat as an error itself */
	if (!ret && device->fb && device->fb->ram && !device->fb->ram->size) {
		nvdev_error(device, "no VRAM found: not initialised\n");
		nvkm_device_fini(device, NVKM_POWEROFF);
		ret = -ENODEV;
	}
	/* The kext's own hold on the device. Every NV_DEVICE object a client creates (the display client's, each GPU
	 * connection's) counts in device->refcount (engine/device/user.c): its init runs nvkm_device_init when the count
	 * leaves 0 and its fini nvkm_device_fini when it returns there. Without this hold, the first client re-ran the
	 * whole device init (on GM20x with gr: a second secure boot) and the last one to go took the GPU down under
	 * everything else. */
	if (!ret) {
		mutex_lock(&device->mutex);
		device->refcount = 1;
		mutex_unlock(&device->mutex);
	}
	adev->init_error = ret;
	adev->inited = ret == 0;
	return ret;
}

int anv_device_fini(struct anv_device *adev, int suspend)
{
	int ret;
	/* the display client's channels and objects go first: they hold engine references and VRAM */
	anv_disp_teardown(adev, 0);
	anv_gpu_teardown(adev);
	mutex_lock(&adev->npci.device.mutex);
	adev->npci.device.refcount = 0;		/* the hold anv_device_init took; the clients' are gone */
	mutex_unlock(&adev->npci.device.mutex);
	ret = nvkm_device_fini(&adev->npci.device, suspend ? NVKM_SUSPEND : NVKM_POWEROFF);
	adev->inited = 0;
	return ret;
}

void anv_device_destroy(struct anv_device **padev)
{
	struct anv_device *adev = *padev;
	struct nvkm_device *device;
	if (!adev)
		return;
	anv_disp_teardown(adev, 1);
	anv_gpu_teardown(adev);
	device = &adev->npci.device;
	nvkm_device_del(&device);
	lk_free_irq(adev->pdev.irq, NULL);
	kfree(adev);
	*padev = NULL;
}

int anv_irq(struct anv_device *adev)
{
	return lk_irq_dispatch(adev->pdev.irq);
}

int anv_device_info(struct anv_device *adev, struct anv_info *info)
{
	struct nvkm_device *device = &adev->npci.device;
	struct nvkm_subdev *subdev;

	memset(info, 0, sizeof(*info));
	info->chipset = device->chipset;
	info->chiprev = device->chiprev;
	info->boot0 = adev->boot0;
	info->crystal_khz = device->crystal;
	info->chip_name = device->chip ? device->chip->name : NULL;
	info->vram_type = -1;
	if (device->fb && device->fb->ram) {
		info->vram_size = device->fb->ram->size;
		info->vram_type = device->fb->ram->type;
	}
	info->inited = adev->inited;
	info->init_error = adev->init_error;
	list_for_each_entry(subdev, &device->subdev, head) {
		if (info->units >= ANV_UNIT_MAX)
			break;
		strscpy(info->unit[info->units].name, subdev->name);
		info->unit[info->units].oneinit_done = subdev->oneinit;
		info->units++;
	}
	return 0;
}

uint32_t anv_rd32(struct anv_device *adev, uint32_t addr)
{
	return nvkm_rd32(&adev->npci.device, addr);
}

void anv_wr32(struct anv_device *adev, uint32_t addr, uint32_t val)
{
	nvkm_wr32(&adev->npci.device, addr, val);
}
