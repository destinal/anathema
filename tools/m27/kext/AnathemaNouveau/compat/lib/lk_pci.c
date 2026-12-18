/* SPDX-License-Identifier: MIT */
/* struct pci_dev on mk_pci config access. */
#include <linux/kernel.h>
#include <linux/pci.h>

int lk_pci_find_capability(struct pci_dev *p, int cap)
{
	int pos, n = 48;	/* bound the walk: a broken list must not loop forever */
	if (!(mk_pci_read(p->mk, PCI_STATUS, 2) & PCI_STATUS_CAP_LIST))
		return 0;
	pos = mk_pci_read(p->mk, PCI_CAPABILITY_LIST, 1) & ~3;
	while (pos >= 0x40 && n--) {
		u32 h = mk_pci_read(p->mk, pos, 2);
		if ((h & 0xff) == (u32)cap)
			return pos;
		pos = (h >> 8) & 0xfc;
	}
	return 0;
}

static const enum pci_bus_speed lk_pcie_speeds[] = {
	PCI_SPEED_UNKNOWN, PCIE_SPEED_2_5GT, PCIE_SPEED_5_0GT, PCIE_SPEED_8_0GT, PCIE_SPEED_16_0GT, PCIE_SPEED_32_0GT,
};

void lk_pci_dev_init(struct pci_dev *p, mk_pci *mk, unsigned int bus, unsigned int devfn)
{
	u32 rom;
	p->mk = mk;
	p->dev.mk = mk;
	p->bus = &p->bus_store;
	p->bus_store.number = bus;
	p->bus_store.self = NULL;
	p->devfn = devfn;
	p->vendor = mk_pci_read(mk, PCI_VENDOR_ID, 2);
	p->device = mk_pci_read(mk, PCI_DEVICE_ID, 2);
	p->subsystem_vendor = mk_pci_read(mk, PCI_SUBSYSTEM_VENDOR_ID, 2);
	p->subsystem_device = mk_pci_read(mk, PCI_SUBSYSTEM_ID, 2);
	p->revision = mk_pci_read(mk, PCI_REVISION_ID, 1);
	p->class = mk_pci_read(mk, PCI_REVISION_ID, 4) >> 8;
	p->pcie_cap = lk_pci_find_capability(p, PCI_CAP_ID_EXP);
	/* nvkm caps the link speed at the bus's; the bridge above is not ours to read, so the card's own maximum
	 * link speed stands in for it (the link trains to the lower of the two anyway) */
	p->bus_store.max_bus_speed = PCI_SPEED_UNKNOWN;
	if (p->pcie_cap) {
		u32 sls = mk_pci_read(mk, p->pcie_cap + PCI_EXP_LNKCAP, 4) & PCI_EXP_LNKCAP_SLS;
		if (sls < ARRAY_SIZE(lk_pcie_speeds))
			p->bus_store.max_bus_speed = lk_pcie_speeds[sls];
		sls = mk_pci_read(mk, p->pcie_cap + PCI_EXP_LNKSTA, 2) & PCI_EXP_LNKSTA_CLS;
		p->bus_store.cur_bus_speed = sls < ARRAY_SIZE(lk_pcie_speeds) ? lk_pcie_speeds[sls] : PCI_SPEED_UNKNOWN;
	}
	/* size the expansion ROM BAR while its decoding is off (as enumeration would) */
	rom = mk_pci_read(mk, PCI_ROM_ADDRESS, 4);
	if ((rom & PCI_ROM_ADDRESS_MASK) && !(rom & PCI_ROM_ADDRESS_ENABLE)) {
		u32 sz;
		mk_pci_write(mk, PCI_ROM_ADDRESS, PCI_ROM_ADDRESS_MASK, 4);
		sz = mk_pci_read(mk, PCI_ROM_ADDRESS, 4) & PCI_ROM_ADDRESS_MASK;
		mk_pci_write(mk, PCI_ROM_ADDRESS, rom, 4);
		if (sz) {
			p->resource[PCI_ROM_RESOURCE].start = rom & PCI_ROM_ADDRESS_MASK;
			p->resource[PCI_ROM_RESOURCE].end = (rom & PCI_ROM_ADDRESS_MASK) + (~sz + 1) - 1;
			p->resource[PCI_ROM_RESOURCE].flags = IORESOURCE_MEM;
		}
	}
	lk_snprintf(p->dev.name, sizeof(p->dev.name), "0000:%02x:%02x.%x", bus, PCI_SLOT(devfn), PCI_FUNC(devfn));
}

void lk_pci_set_master(struct pci_dev *p)
{
	u16 cmd = mk_pci_read(p->mk, PCI_COMMAND, 2);
	if (!(cmd & PCI_COMMAND_MASTER))
		mk_pci_write(p->mk, PCI_COMMAND, cmd | PCI_COMMAND_MASTER, 2);
}

int pcie_capability_read_word(struct pci_dev *p, int pos, u16 *v)
{
	*v = 0;
	if (!p->pcie_cap)
		return -EINVAL;
	*v = mk_pci_read(p->mk, p->pcie_cap + pos, 2);
	return 0;
}

int pcie_capability_read_dword(struct pci_dev *p, int pos, u32 *v)
{
	*v = 0;
	if (!p->pcie_cap)
		return -EINVAL;
	*v = mk_pci_read(p->mk, p->pcie_cap + pos, 4);
	return 0;
}

int pcie_capability_write_word(struct pci_dev *p, int pos, u16 v)
{
	if (!p->pcie_cap)
		return -EINVAL;
	mk_pci_write(p->mk, p->pcie_cap + pos, v, 2);
	return 0;
}

int pcie_capability_clear_and_set_word(struct pci_dev *p, int pos, u16 clear, u16 set)
{
	u16 v;
	int r = pcie_capability_read_word(p, pos, &v);
	if (r)
		return r;
	return pcie_capability_write_word(p, pos, (v & ~clear) | set);
}

int lk_pci_enable_rom(struct pci_dev *p)
{
	u32 rom;
	if (!p->resource[PCI_ROM_RESOURCE].start)
		return -ENODEV;
	rom = mk_pci_read(p->mk, PCI_ROM_ADDRESS, 4);
	mk_pci_write(p->mk, PCI_ROM_ADDRESS, rom | PCI_ROM_ADDRESS_ENABLE, 4);
	return 0;
}

void lk_pci_disable_rom(struct pci_dev *p)
{
	u32 rom = mk_pci_read(p->mk, PCI_ROM_ADDRESS, 4);
	if (rom & PCI_ROM_ADDRESS_ENABLE)
		mk_pci_write(p->mk, PCI_ROM_ADDRESS, rom & ~PCI_ROM_ADDRESS_ENABLE, 4);
}

void __iomem *lk_pci_map_rom(struct pci_dev *p, size_t *size)
{
	struct resource *r = &p->resource[PCI_ROM_RESOURCE];
	void __iomem *va;
	*size = 0;
	if (!r->start || lk_pci_enable_rom(p))
		return NULL;
	if (!(va = ioremap(r->start, resource_size(r)))) {
		lk_pci_disable_rom(p);
		return NULL;
	}
	*size = resource_size(r);
	return va;
}

void lk_pci_unmap_rom(struct pci_dev *p, void __iomem *rom)
{
	iounmap(rom);
	lk_pci_disable_rom(p);
}
