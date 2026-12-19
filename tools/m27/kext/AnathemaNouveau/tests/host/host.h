/* SPDX-License-Identifier: MIT */
/* The host test harness: mk_host.c (mk.h on libc) and fakegpu.c (a fake GM204 on a fake PCI function). */
#ifndef ANV_TEST_HOST_H
#define ANV_TEST_HOST_H
#include <stdint.h>
#include <stddef.h>
#include "mk.h"

void host_init(void);
typedef void host_log_fn(const char *line);
void host_log_set_hook(host_log_fn *fn);
void host_log_quiet(int q);
void host_time_advance(uint64_t ns);
extern uint64_t host_dma_bytes;
/* serve data as firmware file name (mk_firmware_get) */
void host_firmware_add(const char *name, const void *data, uint64_t size);
/* a synthetic VBIOS (tests/host/vbios_synth.c): see there */
const void *vbios_synth(uint64_t *size);

/* ---- fake GPU ---- */
#define FAKE_BAR0_PHYS 0xf0000000ULL
#define FAKE_BAR0_SIZE (16ULL << 20)
#define FAKE_BAR0_GUARD (64ULL << 20)	/* reserved, never mapped, right behind BAR0 */
#define FAKE_BAR1_PHYS 0xe0000000ULL
#define FAKE_BAR1_SIZE (256ULL << 20)
#define FAKE_BAR3_PHYS 0xde000000ULL
#define FAKE_BAR3_SIZE (32ULL << 20)
/* GM204 (nouveau chipset 0x124), revision a1: PMC_BOOT_0 holds the chipset in bits 28:20 and the revision in 7:0 */
#define FAKE_BOOT0_GM204 0x124000a1u

struct fake_gpu;
typedef uint32_t fake_rd_fn(struct fake_gpu *g, uint32_t addr, uint32_t stored);
typedef void fake_wr_fn(struct fake_gpu *g, uint32_t addr, uint32_t val);

struct fake_gpu *fake_gpu_new(uint32_t boot0);
void fake_gpu_free(struct fake_gpu *g);
mk_pci *fake_gpu_pci(struct fake_gpu *g);
/* a register that reacts: rd returns the value read (stored: what was last written), wr sees writes */
void fake_reg_hook(struct fake_gpu *g, uint32_t addr, fake_rd_fn *rd, fake_wr_fn *wr);
void fake_reg_set(struct fake_gpu *g, uint32_t addr, uint32_t val);
uint32_t fake_reg_get(struct fake_gpu *g, uint32_t addr);
/* the access log: every BAR0 access in order; runs of identical accesses fold into one line with a count */
void fake_log_print(struct fake_gpu *g, void *file, size_t max_lines);
size_t fake_log_lines(struct fake_gpu *g);
uint64_t fake_log_accesses(struct fake_gpu *g);
int fake_log_find(struct fake_gpu *g, int write, uint32_t addr);	/* index of the first such access, -1 */
/* the register answers every read with val (a PRI error such as 0xbadf1100), whatever was written */
void fake_reg_prierr(struct fake_gpu *g, uint32_t addr, uint32_t val);
/* accesses beyond BAR0's 16 MiB that got through to the fake (the shim must refuse them all) */
uint64_t fake_gpu_violations(struct fake_gpu *g);
/* raise the GPU interrupt (calls the handler nvkm attached); the handler's result */
int fake_gpu_raise_irq(struct fake_gpu *g);
int fake_gpu_irq_attached(struct fake_gpu *g);

/* the display side (fakedisp.c): see there. Ports: 0 = the DisplayPort connector (AUX channel 0, HPD line 0), 1 =
 * the HDMI connector (DDC bus 1, HPD line 1). Channels: 0 = core, 1 + head = base. */
struct fake_disp_mthd { uint32_t mthd, data; };
void fake_disp_attach(struct fake_gpu *g);
void fake_disp_detach(void);
void fake_disp_sink(int port, int present, const uint8_t *edid, unsigned len, const uint8_t *dpcd, unsigned dpcd_len);
void fake_disp_lt_fail(int fail);			/* DP sinks report no clock recovery (link training fails) */
const uint8_t *fake_disp_dpcd(int port);		/* what the sink's DPCD holds now (0x1000 bytes) */
int fake_disp_hotplug(int port, int present);		/* plug/unplug and raise the GPIO interrupt */
int fake_disp_vblank(int head);				/* -1 when nvkm has the head's vblank interrupt disabled */
void fake_disp_stall(int chid, int stall);		/* GET stops following PUT */
const struct fake_disp_mthd *fake_disp_methods(int chid, size_t *n);	/* every method the channel received */
void fake_disp_methods_clear(void);

/* the host interface (fakefifo.c): see there */
void fake_fifo_attach(struct fake_gpu *g);
void fake_fifo_detach(void);
uint32_t fake_fifo_pmc(struct fake_gpu *g);		/* PMC bits the fifo has pending */
int fake_fifo_nonstall(void);				/* raise the non-stall interrupt */
int fake_fifo_mmu_fault(int unit, uint64_t inst);	/* an MMU fault on the channel whose instance block is at inst */

/* used by mk_host.c */
void *fake_bar_map(uint64_t phys, uint64_t size);
uint32_t fake_pci_read(mk_pci *p, uint32_t off, int width);
void fake_pci_write(mk_pci *p, uint32_t off, uint32_t val, int width);
int fake_irq_attach(mk_pci *p, mk_irq_fn *fn, void *arg);
void fake_irq_detach(mk_pci *p);
#endif
