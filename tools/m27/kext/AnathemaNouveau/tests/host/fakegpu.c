/* SPDX-License-Identifier: MIT */
/*
 * A fake GM204 for the host tests: a PCI function (config space with the BARs, MSI and PCI Express capabilities of
 * a GTX 970) and a sparse 16 MiB BAR0 register file. Every register reads back what was last written to it (0 if
 * never written) unless a hook makes it react. Every BAR0 access is logged in order, for comparison with a trace
 * of a real card (VFIO); the log folds a repeat of any of the last four entries into that entry's count, so
 * polling loops stay a few lines, and a run of same-value accesses to consecutive addresses (clearing memory
 * through the PRAMIN window, reading a zeroed table) into one range line.
 *
 * BAR0 is mapped PROT_NONE: nvkm reaches it only through the shim's ioread/iowrite, which in the host build call
 * lk_host_mmio_rd/wr here; a direct access would fault. Behind BAR0 lies a PROT_NONE guard of FAKE_BAR0_GUARD: an
 * access the shim lets through to it (it must refuse anything past a mapping's end) is counted as a violation
 * (fake_gpu_violations) and answered as a PRI error instead of faulting, so a test can assert there were none. BAR1 and BAR3 (VRAM and instance-memory apertures) are
 * plain anonymous memory and not logged; VRAM itself is not modelled (what nvkm writes through PRAMIN or BAR2 is
 * only readable the same way). No VBIOS is present (no ROM BAR, nothing in PROM or PRAMIN): the tests hand nvkm
 * the synthetic one (vbios_synth.c) as firmware.
 *
 * The registers an imaginary GM204 board reports about itself (memory partitions, LTCs, heads and SORs) are set in
 * board_config; the display side (DMA channels, interrupts, HPD, DDC, DP AUX) lives in fakedisp.c.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include "host.h"

struct reg { uint32_t addr, val; int used; };
struct hook { uint32_t addr, size; fake_rd_fn *rd; fake_wr_fn *wr; };
struct logent { uint8_t write, width, vol; uint32_t addr, last, val; uint64_t count; };	/* last: end of a run */

struct fake_gpu {
	uint8_t cfg[4096];
	struct reg *regs;
	size_t nregs, capregs;
	struct hook hooks[64];
	int nhooks;
	struct hook ranges[16];		/* a hook for every register in [addr, addr + size) */
	int nranges;
	struct logent *log;
	size_t nlog, caplog;
	uint64_t accesses;
	char *bar0, *bar1, *bar3;
	mk_irq_fn *irq_fn;
	void *irq_arg;
	uint32_t boot0;
	uint64_t violations;	/* accesses beyond BAR0 that reached the fake */
	struct { uint32_t addr, val; } prierr[16];	/* registers that answer with a PRI error */
	int nprierr;
};

static struct fake_gpu *cur;	/* the one fake GPU a test runs against */

/* ---- sparse register file (open addressing; registers are never removed) ---- */
static struct reg *reg_slot(struct fake_gpu *g, uint32_t addr, int create)
{
	size_t i;
	if (create && (g->nregs + 1) * 2 > g->capregs) {
		size_t oc = g->capregs, nc = oc ? oc * 2 : 4096;
		struct reg *o = g->regs;
		g->regs = calloc(nc, sizeof(*g->regs));
		g->capregs = nc;
		g->nregs = 0;
		for (i = 0; i < oc; i++)
			if (o[i].used)
				*reg_slot(g, o[i].addr, 1) = o[i];
		free(o);
	}
	if (!g->capregs)
		return NULL;
	for (i = (addr * 2654435761u) % g->capregs;; i = (i + 1) % g->capregs) {
		if (g->regs[i].used && g->regs[i].addr == addr)
			return &g->regs[i];
		if (!g->regs[i].used) {
			if (!create)
				return NULL;
			g->regs[i].used = 1;
			g->regs[i].addr = addr;
			g->regs[i].val = 0;
			g->nregs++;
			return &g->regs[i];
		}
	}
}

void fake_reg_set(struct fake_gpu *g, uint32_t addr, uint32_t val) { reg_slot(g, addr, 1)->val = val; }
uint32_t fake_reg_get(struct fake_gpu *g, uint32_t addr)
{
	struct reg *r = reg_slot(g, addr, 0);
	return r ? r->val : 0;
}

void fake_reg_hook(struct fake_gpu *g, uint32_t addr, fake_rd_fn *rd, fake_wr_fn *wr)
{
	g->hooks[g->nhooks].addr = addr;
	g->hooks[g->nhooks].rd = rd;
	g->hooks[g->nhooks].wr = wr;
	g->nhooks++;
}

void fake_range_hook(struct fake_gpu *g, uint32_t addr, uint32_t size, fake_rd_fn *rd, fake_wr_fn *wr)
{
	g->ranges[g->nranges].addr = addr;
	g->ranges[g->nranges].size = size;
	g->ranges[g->nranges].rd = rd;
	g->ranges[g->nranges].wr = wr;
	g->nranges++;
}

static struct hook *hook_for(struct fake_gpu *g, uint32_t addr)
{
	for (int i = 0; i < g->nhooks; i++)
		if (g->hooks[i].addr == addr)
			return &g->hooks[i];
	for (int i = 0; i < g->nranges; i++)
		if (addr - g->ranges[i].addr < g->ranges[i].size)
			return &g->ranges[i];
	return NULL;
}

/* ---- access log ---- */
static void log_access(struct fake_gpu *g, int write, int width, uint32_t addr, uint32_t val, int vol)
{
	g->accesses++;
	if (g->nlog) {
		struct logent *e = &g->log[g->nlog - 1];
		if (!vol && !e->vol && e->write == write && e->width == width && e->val == val &&
		    addr == e->last + width && e->count == (e->last - e->addr) / width + 1) {
			e->last = addr;
			e->count++;
			return;
		}
	}
	for (size_t k = 0; k < 4 && k < g->nlog; k++) {
		struct logent *e = &g->log[g->nlog - 1 - k];
		if (e->write == write && e->width == width && e->addr == addr && e->last == addr &&
		    (vol || e->val == val)) {
			e->count++;
			e->val = val;
			return;
		}
	}
	if (g->nlog == g->caplog) {
		g->caplog = g->caplog ? g->caplog * 2 : 4096;
		g->log = realloc(g->log, g->caplog * sizeof(*g->log));
	}
	g->log[g->nlog++] = (struct logent){ write, width, vol, addr, addr, val, 1 };
}

size_t fake_log_lines(struct fake_gpu *g) { return g->nlog; }
uint64_t fake_log_accesses(struct fake_gpu *g) { return g->accesses; }

int fake_log_find(struct fake_gpu *g, int write, uint32_t addr)
{
	for (size_t i = 0; i < g->nlog; i++)
		if (g->log[i].write == write && g->log[i].addr == addr)
			return (int)i;
	return -1;
}

int fake_log_find_val(struct fake_gpu *g, int from, int write, uint32_t addr, uint32_t val, uint32_t mask)
{
	for (size_t i = from < 0 ? 0 : (size_t)from; i < g->nlog; i++)
		if (g->log[i].write == write && g->log[i].addr == addr && (g->log[i].val & mask) == (val & mask))
			return (int)i;
	return -1;
}

void fake_log_print(struct fake_gpu *g, void *file, size_t max)
{
	FILE *f = file;
	for (size_t i = 0; i < g->nlog && i < max; i++) {
		struct logent *e = &g->log[i];
		fprintf(f, "%6zu %s%d %06x", i, e->write ? "W" : "R", e->width * 8, e->addr);
		if (e->last != e->addr)
			fprintf(f, "..%06x", e->last);
		fprintf(f, " %s %08x", e->write ? "<-" : "->", e->val);
		if (e->last != e->addr)
			fprintf(f, "  (each of %llu)", (unsigned long long)e->count);
		else if (e->count > 1)
			fprintf(f, "  x%llu%s", (unsigned long long)e->count, e->vol ? " (last value)" : "");
		fputc('\n', f);
	}
	if (g->nlog > max)
		fprintf(f, "   ... %zu more lines\n", g->nlog - max);
}

/* ---- registers that react ---- */
#define PTIMER_TIME_0 0x009400
#define PTIMER_TIME_1 0x009410
#define PCI_MIRROR 0x088000

static uint32_t cfg_rd(struct fake_gpu *g, uint32_t off, int width)
{
	uint32_t v = 0;
	memcpy(&v, g->cfg + (off & 0xfff), width);
	return v;
}

static void cfg_wr(struct fake_gpu *g, uint32_t off, uint32_t val, int width)
{
	off &= 0xfff;
	/* the ROM BAR and the identity registers are read-only here (no ROM is present) */
	if (off < 0x10 && off >= 0x08)
		return;
	if ((off & ~3u) == 0x30 || off < 0x04)
		return;
	memcpy(g->cfg + off, &val, width);
}

void fake_reg_prierr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	g->prierr[g->nprierr].addr = addr;
	g->prierr[g->nprierr].val = val;
	g->nprierr++;
}

uint64_t fake_gpu_violations(struct fake_gpu *g) { return g->violations; }

static uint32_t reg_read(struct fake_gpu *g, uint32_t addr, int width, int *vol)
{
	struct hook *h;
	uint32_t v;
	*vol = 0;
	for (int i = 0; i < g->nprierr; i++)
		if (g->prierr[i].addr == (addr & ~3u))
			return g->prierr[i].val;
	if (addr >= PCI_MIRROR && addr < PCI_MIRROR + 0x1000)
		return cfg_rd(g, addr - PCI_MIRROR, width);
	if (addr == PTIMER_TIME_0 || addr == PTIMER_TIME_1) {
		/* PTIMER counts nanoseconds; each read of the low word moves the virtual clock 1 ms on, so nvkm's
		 * time-limited polls of registers that never change end after a few thousand reads */
		uint64_t ns = mk_now_ns();
		*vol = 1;
		if (addr == PTIMER_TIME_0) {
			host_time_advance(1000000);
			return (uint32_t)ns;
		}
		return (uint32_t)(ns >> 32);
	}
	v = fake_reg_get(g, addr & ~3u);
	if (width < 4)
		v = (v >> ((addr & 3) * 8)) & (width == 1 ? 0xff : 0xffff);
	if ((h = hook_for(g, addr)) && h->rd)
		v = h->rd(g, addr, v);
	return v;
}

static void reg_write(struct fake_gpu *g, uint32_t addr, uint32_t val, int width)
{
	struct hook *h;
	if (addr >= PCI_MIRROR && addr < PCI_MIRROR + 0x1000) {
		cfg_wr(g, addr - PCI_MIRROR, val, width);
		return;
	}
	if (width < 4) {
		uint32_t sh = (addr & 3) * 8, m = (width == 1 ? 0xffu : 0xffffu) << sh;
		uint32_t o = fake_reg_get(g, addr & ~3u);
		val = (o & ~m) | ((val << sh) & m);
		addr &= ~3u;
	}
	fake_reg_set(g, addr, val);
	if ((h = hook_for(g, addr)) && h->wr)
		h->wr(g, addr, val);
}

/* ---- the shim's MMIO hooks (ANV_HOST build of compat/include/linux/io.h) ---- */
uint64_t lk_host_mmio_rd(const volatile void *addr, int width)
{
	const char *a = (const char *)addr;
	struct fake_gpu *g = cur;
	if (g && a >= g->bar0 && a < g->bar0 + FAKE_BAR0_SIZE) {
		int vol;
		uint32_t off = (uint32_t)(a - g->bar0);
		uint32_t v = reg_read(g, off, width, &vol);
		log_access(g, 0, width, off, v, vol);
		return v;
	}
	if (g && a >= g->bar0 + FAKE_BAR0_SIZE && a < g->bar0 + FAKE_BAR0_SIZE + FAKE_BAR0_GUARD) {
		g->violations++;
		return 0xbadf1100;
	}
	switch (width) {
	case 1: return *(const volatile uint8_t *)addr;
	case 2: return *(const volatile uint16_t *)addr;
	case 4: return *(const volatile uint32_t *)addr;
	default: return *(const volatile uint64_t *)addr;
	}
}

void lk_host_mmio_wr(volatile void *addr, uint64_t val, int width)
{
	char *a = (char *)addr;
	struct fake_gpu *g = cur;
	if (g && a >= g->bar0 && a < g->bar0 + FAKE_BAR0_SIZE) {
		uint32_t off = (uint32_t)(a - g->bar0);
		if (width == 8) {
			reg_write(g, off, (uint32_t)val, 4);
			log_access(g, 1, 4, off, (uint32_t)val, 0);
			reg_write(g, off + 4, (uint32_t)(val >> 32), 4);
			log_access(g, 1, 4, off + 4, (uint32_t)(val >> 32), 0);
			return;
		}
		reg_write(g, off, (uint32_t)val, width);
		log_access(g, 1, width, off, (uint32_t)val, 0);
		return;
	}
	if (g && a >= g->bar0 + FAKE_BAR0_SIZE && a < g->bar0 + FAKE_BAR0_SIZE + FAKE_BAR0_GUARD) {
		g->violations++;
		return;
	}
	switch (width) {
	case 1: *(volatile uint8_t *)addr = (uint8_t)val; break;
	case 2: *(volatile uint16_t *)addr = (uint16_t)val; break;
	case 4: *(volatile uint32_t *)addr = (uint32_t)val; break;
	default: *(volatile uint64_t *)addr = val; break;
	}
}

/* ---- the imaginary board's configuration, as the hardware reports it ----
 * Memory: 4 FBPs, each with one FBPA of 1024 MiB and two LTCs, nothing floorswept (fb/ramgf100.c, ramgm200.c and
 * ramgk104.c read these), 8 LTCs of 2 slices (ltc/gm200.c). Display: 4 heads, no DAC, SOR0-3 (disp/gf119.c head/dac/sor counts). */
static void board_config(struct fake_gpu *g)
{
	fake_reg_set(g, 0x022438, 4);		/* FBPs */
	fake_reg_set(g, 0x021c14, 0);		/* FBPs disabled (mask) */
	fake_reg_set(g, 0x022554, 0);		/* FBPAs disabled (mask) */
	fake_reg_set(g, 0x022450, 2);		/* LTCs per FBP */
	fake_reg_set(g, 0x022458, 1);		/* FBPAs per FBP */
	fake_reg_set(g, 0x021d38, 0);		/* FBPs without memory (mask) */
	for (int i = 0; i < 4; i++) {
		fake_reg_set(g, 0x021d70 + i * 4, 0);	/* LTCs disabled in FBP i (mask) */
		fake_reg_set(g, 0x11020c + i * 0x1000, 1024);	/* MiB behind FBPA i */
	}
	fake_reg_set(g, 0x12006c, 8);		/* LTCs (ltc/gm200.c) */
	fake_reg_set(g, 0x17e280, 2u << 28);	/* slices per LTC */
	fake_reg_set(g, 0x022448, 4);		/* heads */
	fake_reg_set(g, 0x612004, 0x00000f0f);	/* present: heads 0-3 (3:0), DACs none (7:4), SORs 0-3 (15:8) */
	fake_reg_set(g, 0x08a15c, 0x4000000f);	/* SORs 0-3 have an HDA pin (disp/gm200.c gm200_sor_new: bit 30 valid) */
}

/* ---- PCI ---- */
static void cfg_put(struct fake_gpu *g, uint32_t off, uint32_t val, int width) { memcpy(g->cfg + off, &val, width); }

struct fake_gpu *fake_gpu_new(uint32_t boot0)
{
	struct fake_gpu *g = calloc(1, sizeof(*g));
	g->boot0 = boot0;
	g->bar0 = mmap(NULL, FAKE_BAR0_SIZE + FAKE_BAR0_GUARD, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
	g->bar1 = mmap(NULL, FAKE_BAR1_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
	g->bar3 = mmap(NULL, FAKE_BAR3_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);

	/* GTX 970: 10de:13c2, VGA class, BAR0 32-bit 16 MiB, BAR1 64-bit prefetchable 256 MiB, BAR3 64-bit
	 * prefetchable 32 MiB; capabilities: PM at 0x60, MSI at 0x68, PCI Express (v2 endpoint, 8 GT/s x16) at 0x78 */
	cfg_put(g, 0x00, 0x13c210de, 4);
	cfg_put(g, 0x04, 0x00100007, 4);
	cfg_put(g, 0x08, 0x030000a1, 4);
	cfg_put(g, 0x10, (uint32_t)FAKE_BAR0_PHYS, 4);
	cfg_put(g, 0x14, (uint32_t)FAKE_BAR1_PHYS | 0xc, 4);
	cfg_put(g, 0x18, 0, 4);
	cfg_put(g, 0x1c, (uint32_t)FAKE_BAR3_PHYS | 0xc, 4);
	cfg_put(g, 0x20, 0, 4);
	cfg_put(g, 0x2c, 0x316010de, 4);
	cfg_put(g, 0x30, 0, 4);
	cfg_put(g, 0x34, 0x60, 1);
	cfg_put(g, 0x3c, 0x010b, 2);
	cfg_put(g, 0x60, 0x00036801, 4);		/* PM, next 0x68 */
	cfg_put(g, 0x68, 0x00807805, 4);		/* MSI 64-bit, next 0x78 */
	cfg_put(g, 0x78, 0x00020010, 4);		/* PCIe v2 endpoint, last */
	cfg_put(g, 0x78 + 0x0c, 0x00000103, 4);	/* LNKCAP: 8 GT/s, x16 */
	cfg_put(g, 0x78 + 0x12, 0x0103, 2);		/* LNKSTA: 8 GT/s, x16 */

	fake_reg_set(g, 0x000000, boot0);	/* PMC_BOOT_0 */
	fake_reg_set(g, 0x000004, 0x00000000);	/* PMC_BOOT_1: little-endian, not a vGPU */
	fake_reg_set(g, 0x101000, 0x00400000);	/* strap: 27 MHz crystal */
	fake_reg_set(g, 0x02240c, 0x00000002);	/* devinit has run (the option ROM POSTed the card, as for the boot GPU) */
	board_config(g);
	fake_disp_attach(g);
	fake_fifo_attach(g);
	fake_falcon_attach(g);
	cur = g;
	return g;
}

void fake_gpu_free(struct fake_gpu *g)
{
	if (cur == g)
		cur = NULL;
	fake_disp_detach();
	fake_fifo_detach();
	fake_falcon_detach();
	munmap(g->bar0, FAKE_BAR0_SIZE + FAKE_BAR0_GUARD);
	munmap(g->bar1, FAKE_BAR1_SIZE);
	munmap(g->bar3, FAKE_BAR3_SIZE);
	free(g->regs);
	free(g->log);
	free(g);
}

/* the mk_pci handle of the fake function is the fake_gpu itself */
mk_pci *fake_gpu_pci(struct fake_gpu *g) { return (mk_pci *)g; }

uint32_t fake_pci_read(mk_pci *p, uint32_t off, int width) { return cfg_rd((struct fake_gpu *)p, off, width); }
void fake_pci_write(mk_pci *p, uint32_t off, uint32_t val, int width) { cfg_wr((struct fake_gpu *)p, off, val, width); }

void *fake_bar_map(uint64_t phys, uint64_t size)
{
	struct fake_gpu *g = cur;
	if (!g)
		return NULL;
	if (phys >= FAKE_BAR0_PHYS && phys + size <= FAKE_BAR0_PHYS + FAKE_BAR0_SIZE)
		return g->bar0 + (phys - FAKE_BAR0_PHYS);
	if (phys >= FAKE_BAR1_PHYS && phys + size <= FAKE_BAR1_PHYS + FAKE_BAR1_SIZE)
		return g->bar1 + (phys - FAKE_BAR1_PHYS);
	if (phys >= FAKE_BAR3_PHYS && phys + size <= FAKE_BAR3_PHYS + FAKE_BAR3_SIZE)
		return g->bar3 + (phys - FAKE_BAR3_PHYS);
	return NULL;
}

int fake_irq_attach(mk_pci *p, mk_irq_fn *fn, void *arg)
{
	struct fake_gpu *g = (struct fake_gpu *)p;
	if (g->irq_fn)
		return -1;
	g->irq_fn = fn;
	g->irq_arg = arg;
	return 0;
}

void fake_irq_detach(mk_pci *p)
{
	struct fake_gpu *g = (struct fake_gpu *)p;
	g->irq_fn = NULL;
	g->irq_arg = NULL;
}

int fake_gpu_irq_attached(struct fake_gpu *g) { return g->irq_fn != NULL; }

void fake_gpu_power_cycle(struct fake_gpu *g, int lose)
{
	if (!lose)
		return;
	fake_reg_set(g, 0x02240c, fake_reg_get(g, 0x02240c) & ~0x00000002u);
	/* anonymous pages given back read zero again: the apertures' contents are gone, cheaply */
	madvise(g->bar1, FAKE_BAR1_SIZE, MADV_DONTNEED);
	madvise(g->bar3, FAKE_BAR3_SIZE, MADV_DONTNEED);
	fake_falcon_power_loss();
}
int fake_gpu_raise_irq(struct fake_gpu *g) { return g->irq_fn ? g->irq_fn(g->irq_arg) : -1; }
