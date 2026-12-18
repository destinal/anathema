/* SPDX-License-Identifier: MIT */
/*
 * The host-interface side of the fake GM204 (fakegpu.c): enough behaviour behind the registers nvkm's gm200 fifo
 * touches for channels to be made, scheduled and torn down, and for the tests to play the GPU's part. Modelled from
 * how the MIT nvkm sources drive the registers (engine/fifo/gf100.c, gk104.c, gm107.c, gm200.c, subdev/top/gk104.c):
 *
 *   - Device-info table (0x022700, top/gk104.c's format): an imaginary GM204 with GR (runlist 0), CE0 (runlist 1),
 *     CE1 (runlist 2) and CE2 (runlist 0, beside GR). Engine ids, interrupt and reset bits and MMU fault ids are made
 *     up; nothing here is NVIDIA data.
 *   - PBDMAs (0x002004: 3) serving one runlist each (0x002390 + n * 4); channels (0x002008: 512).
 *   - Interrupts: 0x002100 is write-1-to-clear; PMC (0x000100, fakedisp.c) shows fifo (bit 8) while 0x002100 & 0x002140
 *     has a bit set. fake_fifo_nonstall raises the non-stall interrupt (bit 31), fake_fifo_mmu_fault an MMU fault on
 *     an instance block (bit 28, unit registers 0x002800 + unit * 0x10, pending units at 0x00259c, write-1-to-clear).
 *   - Runlists are never pending (0x002284 + id * 8 bit 20 reads 0) and preempts finish at once (0x002634 bit 20 0):
 *     the stored values never have those bits, so no hooks are needed for them.
 */
#include <stdio.h>
#include <string.h>
#include "host.h"

static struct {
	struct fake_gpu *g;
	uint32_t intr;		/* 0x002100 */
	uint32_t faults;	/* 0x00259c */
} ff;

static uint32_t intr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; (void)stored; return ff.intr; }
static void intr_wr(struct fake_gpu *g, uint32_t addr, uint32_t val) { (void)g; (void)addr; ff.intr &= ~val; }
static uint32_t fault_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; (void)stored; return ff.faults; }
static void fault_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	(void)g; (void)addr;
	ff.faults &= ~val;
	if (!ff.faults)
		ff.intr &= ~0x10000000u;	/* the MMU fault interrupt ends with its last unit */
}

uint32_t fake_fifo_pmc(struct fake_gpu *g)
{
	return ff.g == g && (ff.intr & fake_reg_get(g, 0x002140)) ? 0x00000100 : 0;
}

/* one device in top/gk104.c's format: ENGINE_TYPE, DATA (address, fault id), ENUM (engine, runlist, intr, reset) */
static int top_dev(struct fake_gpu *g, int i, uint32_t type, uint32_t addr, uint32_t fault, uint32_t engine,
		   uint32_t runlist, uint32_t intr, uint32_t reset)
{
	fake_reg_set(g, 0x022700 + i++ * 4, 0x80000000 | type << 2 | 3);
	fake_reg_set(g, 0x022700 + i++ * 4, 0x80000000 | (addr & 0x00fff000) | fault << 3 | 4 | 1);
	fake_reg_set(g, 0x022700 + i++ * 4, engine << 26 | 0x20 | runlist << 21 | 0x10 | intr << 15 | 0x8 | reset << 9 | 0x4 | 2);
	return i;
}

void fake_fifo_attach(struct fake_gpu *g)
{
	int i = 0;
	memset(&ff, 0, sizeof(ff));
	ff.g = g;
	i = top_dev(g, i, 0, 0x400000, 0x00, 0, 0, 12, 12);	/* GR */
	i = top_dev(g, i, 1, 0x104000, 0x15, 1, 1, 5, 6);	/* CE0 */
	i = top_dev(g, i, 2, 0x105000, 0x16, 2, 2, 6, 7);	/* CE1 */
	i = top_dev(g, i, 3, 0x106000, 0x1b, 3, 0, 7, 21);	/* CE2 (GRCE) */
	fake_reg_set(g, 0x002004, 3);				/* PBDMAs */
	fake_reg_set(g, 0x002008, 512);				/* channels */
	for (int p = 0; p < 3; p++)
		fake_reg_set(g, 0x002390 + p * 4, 1u << p);	/* PBDMA p serves runlist p */
	fake_reg_hook(g, 0x002100, intr_rd, intr_wr);
	fake_reg_hook(g, 0x00259c, fault_rd, fault_wr);
}

void fake_fifo_detach(void) { memset(&ff, 0, sizeof(ff)); }

int fake_fifo_nonstall(void)
{
	ff.intr |= 0x80000000;
	return fake_gpu_raise_irq(ff.g);
}

int fake_fifo_mmu_fault(int unit, uint64_t inst)
{
	fake_reg_set(ff.g, 0x002800 + unit * 0x10, (uint32_t)(inst >> 12));
	fake_reg_set(ff.g, 0x002804 + unit * 0x10, 0x00001000);	/* the faulting address, low */
	fake_reg_set(ff.g, 0x002808 + unit * 0x10, 0);
	fake_reg_set(ff.g, 0x00280c + unit * 0x10, 0x00000002);	/* a reason code */
	ff.faults |= 1u << unit;
	ff.intr |= 0x10000000;
	return fake_gpu_raise_irq(ff.g);
}
