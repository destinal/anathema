/* SPDX-License-Identifier: MIT */
/* struct pci_dev for nvkm: filled by glue/anv.c from the kext's description of the GPU (anv_pci_desc); config space
 * goes to mk_pci_read/write. Only the calls nvkm makes on GM20x are here. */
#ifndef ANV_LINUX_PCI_H
#define ANV_LINUX_PCI_H
#include <linux/types.h>
#include <linux/device.h>
#include <linux/dma-mapping.h>
#include <linux/io.h>
#include <linux/pci_regs.h>
#include <linux/pci_ids.h>
#include <mk.h>

enum pci_bus_speed {
	PCIE_SPEED_2_5GT = 0x14,
	PCIE_SPEED_5_0GT = 0x15,
	PCIE_SPEED_8_0GT = 0x16,
	PCIE_SPEED_16_0GT = 0x17,
	PCIE_SPEED_32_0GT = 0x18,
	PCIE_SPEED_64_0GT = 0x19,
	PCI_SPEED_UNKNOWN = 0xff,
};
struct pci_bus {
	unsigned char number;
	enum pci_bus_speed max_bus_speed;
	enum pci_bus_speed cur_bus_speed;
	struct pci_dev *self;
};
#define IORESOURCE_IO 0x100
#define IORESOURCE_MEM 0x200
#define IORESOURCE_PREFETCH 0x2000
#define IORESOURCE_MEM_64 0x100000
struct resource {
	resource_size_t start;
	resource_size_t end;
	unsigned long flags;
	const char *name;
};
static inline resource_size_t resource_size(const struct resource *r) { return r->end - r->start + 1; }
#define PCI_NUM_RESOURCES 7
#define PCI_ROM_RESOURCE 6
struct pci_dev {
	struct device dev;
	struct pci_bus *bus;
	unsigned int devfn;
	unsigned short vendor;
	unsigned short device;
	unsigned short subsystem_vendor;
	unsigned short subsystem_device;
	unsigned int class;
	u8 revision;
	u8 pcie_cap;		/* offset of the PCI Express capability, 0 if none */
	unsigned int irq;
	bool msi_enabled;
	struct resource resource[PCI_NUM_RESOURCES];
	u64 rom;		/* a copy of the ROM the firmware left in memory (physical), 0 if none */
	size_t romlen;
	mk_pci *mk;
	struct pci_bus bus_store;
};
#define to_pci_dev(d) container_of((d), struct pci_dev, dev)
#define dev_is_pci(d) ((d) != NULL && (d)->mk != NULL)
#define PCI_DEVFN(slot, fn) ((((slot) & 0x1f) << 3) | ((fn) & 0x07))
#define PCI_SLOT(devfn) (((devfn) >> 3) & 0x1f)
#define PCI_FUNC(devfn) ((devfn) & 0x07)
#define pci_resource_start(p, b) ((p)->resource[(b)].start)
#define pci_resource_end(p, b) ((p)->resource[(b)].end)
#define pci_resource_len(p, b) ((p)->resource[(b)].start ? resource_size(&(p)->resource[(b)]) : 0)
#define pci_resource_flags(p, b) ((p)->resource[(b)].flags)
static inline int pci_domain_nr(struct pci_bus *b) { (void)b; return 0; }
static inline void *pci_get_drvdata(struct pci_dev *p) { return p->dev.driver_data; }
static inline void pci_set_drvdata(struct pci_dev *p, void *d) { p->dev.driver_data = d; }
static inline const char *pci_name(const struct pci_dev *p) { return p->dev.name; }

static inline int pci_read_config_byte(const struct pci_dev *p, int o, u8 *v) { *v = (u8)mk_pci_read(p->mk, o, 1); return 0; }
static inline int pci_read_config_word(const struct pci_dev *p, int o, u16 *v) { *v = (u16)mk_pci_read(p->mk, o, 2); return 0; }
static inline int pci_read_config_dword(const struct pci_dev *p, int o, u32 *v) { *v = mk_pci_read(p->mk, o, 4); return 0; }
static inline int pci_write_config_byte(const struct pci_dev *p, int o, u8 v) { mk_pci_write(p->mk, o, v, 1); return 0; }
static inline int pci_write_config_word(const struct pci_dev *p, int o, u16 v) { mk_pci_write(p->mk, o, v, 2); return 0; }
static inline int pci_write_config_dword(const struct pci_dev *p, int o, u32 v) { mk_pci_write(p->mk, o, v, 4); return 0; }
static inline bool pci_is_pcie(struct pci_dev *p) { return p->pcie_cap != 0; }
static inline int pci_pcie_cap(struct pci_dev *p) { return p->pcie_cap; }
int lk_pci_find_capability(struct pci_dev *p, int cap);
#define pci_find_capability lk_pci_find_capability
int pcie_capability_read_word(struct pci_dev *p, int pos, u16 *v);
int pcie_capability_read_dword(struct pci_dev *p, int pos, u32 *v);
int pcie_capability_write_word(struct pci_dev *p, int pos, u16 v);
int pcie_capability_clear_and_set_word(struct pci_dev *p, int pos, u16 clear, u16 set);
/* fills a pci_dev from config space (ids, revision, PCIe capability); called by glue/anv.c */
void lk_pci_dev_init(struct pci_dev *p, mk_pci *mk, unsigned int bus, unsigned int devfn);

/* the device is already enabled and bus-mastering by the kext */
static inline int pci_enable_device(struct pci_dev *p) { (void)p; return 0; }
static inline void pci_disable_device(struct pci_dev *p) { (void)p; }
void lk_pci_set_master(struct pci_dev *p);
#define pci_set_master lk_pci_set_master
/* MSI: the kext decides how the interrupt is delivered (mk_irq_attach); nvkm only needs to know whether it is MSI,
 * to rearm it. anv_pci_desc.msi tells. */
static inline int pci_enable_msi(struct pci_dev *p) { return p->msi_enabled ? 0 : -ENOTSUPP; }
static inline void pci_disable_msi(struct pci_dev *p) { (void)p; }
/* expansion ROM BAR (config 0x30) */
int lk_pci_enable_rom(struct pci_dev *p);
void lk_pci_disable_rom(struct pci_dev *p);
void __iomem *lk_pci_map_rom(struct pci_dev *p, size_t *size);
void lk_pci_unmap_rom(struct pci_dev *p, void __iomem *rom);
#define pci_enable_rom lk_pci_enable_rom
#define pci_disable_rom lk_pci_disable_rom
#define pci_map_rom lk_pci_map_rom
#define pci_unmap_rom lk_pci_unmap_rom
static inline struct pci_dev *pci_get_domain_bus_and_slot(int d, unsigned int b, unsigned int f) { (void)d; (void)b; (void)f; return NULL; }
static inline void pci_dev_put(struct pci_dev *p) { (void)p; }
static inline enum pci_bus_speed pcie_get_speed_cap(struct pci_dev *p) { return p->bus->max_bus_speed; }
#endif
