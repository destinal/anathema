/* SPDX-License-Identifier: MIT */
/*
 * The display side of the fake GM204 (fakegpu.c): just enough behaviour behind the registers nvkm and our mode-set
 * client touch for the host tests to exercise them. Nothing here models the display engine's output; it models
 * the interfaces, from how the MIT nvkm sources drive them:
 *
 *   - DMA channels (disp/gf119.c, chan.c): a PUT write at 0x640000 + chid * 0x1000 makes GET (+4) follow at once
 *     (unless the test stalls the channel), and the methods between the old GET and the new PUT are decoded from
 *     the push buffer (whose address nvkm wrote to 0x610494 + chid * 0x10; it must be in system memory, target 3)
 *     into a per-channel log the tests read. An UPDATE (0x80) after a notifier control with the "write + awaken"
 *     mode raises the channel's awaken interrupt (0x61008c), which nvkm turns into its channel event. The notifier
 *     itself lives in VRAM, which the fake does not model, so it is never written.
 *   - PIO channels (disp/gf119.c gf119_disp_pioc_init/fini): the cursor channels (user/ctrl 13 + head) read active
 *     (0x610490 + ctrl * 0x10 bits 17:16 = 1) while nvkm has bit 0 set, and their methods are the writes into their
 *     user area (0x640000 + chid * 0x1000 + method), logged per channel like the DMA channels' methods.
 *   - Interrupts: 0x000100 (PMC) shows the display (bit 26) and GPIO/I2C (bit 21) sources as pending while their
 *     own status registers have bits set; 0x610088 summarises the display's (awaken, per-head vblank); the status
 *     registers are write-1-to-clear.
 *   - Vblank: 0x6100bc + head * 0x800, raised by the test when nvkm has enabled it (0x6100c0 bit 0).
 *   - Hot-plug: GPIO lines sense high (0x00d610 + line * 4, bit 14) while their sink is plugged; plugging and
 *     unplugging set the gk104 GPIO interrupt status (0x00dc00: lines going high in 15:0, low in 31:16).
 *   - DDC: an I2C slave on each bit-banged bus (gf119 bus at 0x00d014 + port * 0x20: drive SCL bit 0, SDA bit 1,
 *     sense SCL bit 4, SDA bit 5) answering at 0x50 (EDID, byte pointer) and 0x30 (E-DDC segment).
 *   - DP AUX (gm200 at 0x00d930 + ch * 0x50): native reads/writes of a DPCD array, and I2C-over-AUX to the same
 *     EDID slave; reply ACK, or the I2C NACK / timeout codes when nothing answers.
 *   - SCDC (HDMI 2.0): an I2C slave at 0x54 on the DDC bus of a sink the test gives one (fake_disp_scdc): a byte
 *     offset, then reads and writes of 256 registers; Sink_Version 1; Scrambler_Status (0x21 bit 0) follows the
 *     Scrambling_Enable the source writes to TMDS_Config (0x20), as a sink that detected the scrambled link.
 *   - HDA (gf119_sor_hda_*): the ELD data port 0x10ec00 + SOR * 0x30 + head * 4 ((index << 8) | byte) is captured per
 *     SOR and head (fake_disp_eld); the control word after it (+0x10) is stored. DP audio enable (0x616618 +
 *     head * 0x800) completes at once (bit 31 reads 0).
 *
 * The sinks, EDIDs and DPCD contents come from the tests; nothing here is NVIDIA data.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "host.h"

#define NCHAN 5			/* core (0) and the four base channels (1 + head) */
#define CURS0 13		/* the cursor channels: 13 + head */
#define NLOG (CURS0 + 4)
#define NPORT 2

struct i2c_slave {
	int scl, sda_m, sda_s;	/* master's drive, slave's drive (1 = released) */
	int mode;		/* 0 idle, 1 receiving, 2 transmitting */
	int k, first, rw, ack;
	uint8_t byte;
};

struct sink {
	int present;		/* plugged: HPD high, answers on DDC/AUX */
	uint8_t edid[512];
	unsigned edid_len;
	unsigned ptr, seg;	/* EDID slave's byte pointer and E-DDC segment */
	int scdc;		/* an SCDC slave at 0x54 */
	uint8_t scdc_reg[256];
	unsigned scdc_ptr;
	int scdc_writes;	/* register writes */
};

static struct fdisp {
	struct fake_gpu *g;
	uint32_t awaken, vbl[4], gpio_stat;
	struct fake_disp_mthd *log[NLOG];
	size_t nlog[NLOG], caplog[NLOG];
	uint32_t ntfy_ctl[NCHAN];
	int stall[NCHAN];
	struct sink sink[NPORT];	/* port n: DDC bus n, AUX channel n, HPD GPIO line n */
	struct i2c_slave bus[NPORT];
	uint8_t dpcd[NPORT][0x1000];
	int lt_fail;
	uint8_t eld[4][4][0x80];	/* per SOR and head */
} fd;

/* ---- the EDID/E-DDC slave, shared by the bit-banged bus and I2C-over-AUX ---- */
static int slave_write(struct sink *s, uint8_t addr, uint8_t byte, int first)
{
	if (s->present && s->scdc && addr == 0x54) {
		if (first) {
			s->scdc_ptr = byte;
		} else {
			uint8_t r = (uint8_t)s->scdc_ptr++;
			s->scdc_reg[r] = byte;
			s->scdc_writes++;
			if (r == 0x20)
				s->scdc_reg[0x21] = byte & 1;
		}
		return 1;
	}
	if (!s->present || !s->edid_len)
		return 0;
	if (addr == 0x30) {
		s->seg = byte;
		return 1;
	}
	if (addr == 0x50) {
		if (first)
			s->ptr = byte;
		return 1;
	}
	return 0;
}

static int slave_read(struct sink *s, uint8_t addr, uint8_t *byte)
{
	if (s->present && s->scdc && addr == 0x54) {
		*byte = s->scdc_reg[(uint8_t)s->scdc_ptr++];
		return 1;
	}
	if (!s->present || !s->edid_len || addr != 0x50)
		return 0;
	*byte = s->edid[(s->seg * 256 + s->ptr++) % s->edid_len];
	return 1;
}

/* ---- the bit-banged DDC bus ---- */
static void bus_edge(int port, int scl, int sda)
{
	struct i2c_slave *b = &fd.bus[port];
	struct sink *s = &fd.sink[port];
	int line;

	if (b->scl && scl && sda != b->sda_m) {
		if (!sda) {			/* START (or repeated START) */
			b->mode = 1;
			b->k = 0;
			b->byte = 0;
			b->first = -1;		/* the next byte is an address */
		} else {			/* STOP */
			b->mode = 0;
		}
		b->sda_s = 1;
		b->sda_m = sda;
		return;
	}
	b->sda_m = sda;
	if (scl == b->scl)
		return;
	b->scl = scl;
	line = b->sda_m & b->sda_s;

	if (b->mode == 1) {
		if (scl) {			/* rising: sample */
			if (b->k < 8) {
				b->byte = b->byte << 1 | line;
				b->k++;
			}
		} else if (b->k == 8) {		/* falling after the 8th bit: acknowledge or not */
			int ack;
			if (b->first == -1) {
				b->rw = b->byte & 1;
				b->ack = (b->byte >> 1);	/* remember the address */
				ack = s->present && ((s->edid_len && (b->ack == 0x50 || b->ack == 0x30)) ||
						     (s->scdc && b->ack == 0x54));
				b->first = 1;
			} else {
				ack = slave_write(s, b->ack, b->byte, b->first);
				b->first = 0;
			}
			if (ack) {
				b->sda_s = 0;
				b->k = 9;
			} else {
				b->sda_s = 1;
				b->mode = 0;
			}
		} else if (b->k == 9) {		/* falling at the end of the acknowledge clock */
			b->sda_s = 1;
			b->k = 0;
			b->byte = 0;
			if (b->rw && b->first == 1) {
				b->mode = 2;
				slave_read(s, b->ack, &b->byte);
				b->sda_s = (b->byte >> 7) & 1;
			}
		}
	} else if (b->mode == 2) {
		if (scl) {
			if (b->k < 8)
				b->k++;
			else if (b->k == 8) {	/* the master's acknowledge */
				b->first = !line;	/* reused: 1 = more bytes wanted */
				b->k = 9;
			}
		} else {
			if (b->k < 8)
				b->sda_s = (b->byte >> (7 - b->k)) & 1;
			else if (b->k == 8)
				b->sda_s = 1;
			else if (b->k == 9) {
				if (b->first) {
					slave_read(s, b->ack, &b->byte);
					b->k = 0;
					b->sda_s = (b->byte >> 7) & 1;
				} else {
					b->sda_s = 1;
					b->mode = 0;
				}
			}
		}
	}
}

static uint32_t bus_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	struct i2c_slave *b = &fd.bus[(addr - 0x00d014) / 0x20];
	(void)g;
	return (stored & ~0x30u) | (uint32_t)b->scl << 4 | (uint32_t)(b->sda_m & b->sda_s) << 5;
}

static void bus_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	(void)g;
	bus_edge((addr - 0x00d014) / 0x20, val & 1, (val >> 1) & 1);
}

/* ---- DP AUX ---- */
static uint32_t aux_ctrl_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	(void)g; (void)addr;
	/* the "magic" handshake gm200_i2c_aux_init waits for: request 1 in 22:20 is answered with 1 in 26:24 (a
	 * status field: what nvkm writes back there is ignored) */
	stored &= ~0x07000000u;
	if ((stored & 0x00700000) == 0x00100000)
		stored |= 0x01000000;
	return stored;
}

static uint32_t aux_stat_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	int ch = (addr - 0x00d958) / 0x50;
	(void)g;
	return (stored & ~0x10000000u) | (fd.sink[ch].present ? 0x10000000 : 0);
}

static void dpcd_write(int ch, uint32_t addr, uint8_t v)
{
	if (addr >= sizeof(fd.dpcd[0]))
		return;
	fd.dpcd[ch][addr] = v;
}

static void aux_ctrl_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	int ch = (addr - 0x00d954) / 0x50;
	uint32_t base = ch * 0x50, type, size, a, stat = 0, i;
	struct sink *s = &fd.sink[ch];
	uint8_t buf[16] = { 0 };

	fake_reg_set(g, addr, val & ~0x07000000u);
	if (!(val & 0x00010000))
		return;
	type = (val >> 12) & 0xf;
	size = (val & 0x100) ? 0 : (val & 0xff) + 1;
	a = fake_reg_get(g, 0x00d950 + base);
	for (i = 0; i < 16; i += 4) {
		uint32_t w = fake_reg_get(g, 0x00d930 + base + i);
		memcpy(&buf[i], &w, 4);
	}
	if (!s->present) {
		stat = 0x00000100;		/* no reply */
	} else if (type == 9) {			/* native read */
		for (i = 0; i < size; i++)
			buf[i] = a + i < sizeof(fd.dpcd[0]) ? fd.dpcd[ch][a + i] : 0;
		stat = size;
	} else if (type == 8) {			/* native write */
		for (i = 0; i < size; i++)
			dpcd_write(ch, a + i, buf[i]);
	} else if ((type & ~4u) == 1) {		/* I2C read (4: middle of transaction) */
		for (i = 0; i < size; i++)
			if (!slave_read(s, a, &buf[i]))
				break;
		stat = i == size ? size : 0x00040000;	/* I2C NACK when the slave is absent */
	} else if ((type & ~4u) == 0) {		/* I2C write */
		int ok = size == 0 ? (a == 0x50 || a == 0x30) && s->edid_len : 1;
		for (i = 0; i < size; i++)
			ok &= slave_write(s, a, buf[i], i == 0);
		stat = ok ? 0 : 0x00040000;
	}
	for (i = 0; i < 16; i += 4) {
		uint32_t w;
		memcpy(&w, &buf[i], 4);
		fake_reg_set(g, 0x00d940 + base + i, w);
	}
	fake_reg_set(g, 0x00d958 + base, stat);
	fake_reg_set(g, 0x00d954 + base, val & ~0x07010000u);	/* done */
}

/* ---- channels ---- */
static void log_mthd(int chid, uint32_t mthd, uint32_t data)
{
	if (fd.nlog[chid] == fd.caplog[chid]) {
		fd.caplog[chid] = fd.caplog[chid] ? fd.caplog[chid] * 2 : 256;
		fd.log[chid] = realloc(fd.log[chid], fd.caplog[chid] * sizeof(*fd.log[chid]));
	}
	fd.log[chid][fd.nlog[chid]++] = (struct fake_disp_mthd){ mthd, data };
}

static void put_wr(struct fake_gpu *g, uint32_t addr, uint32_t put)
{
	int chid = (addr - 0x640000) / 0x1000;
	uint32_t get = fake_reg_get(g, addr + 4), push = fake_reg_get(g, 0x610494 + chid * 0x10);
	uint32_t *pb, guard = 0;
	uint64_t phys = (uint64_t)(push & ~0xfu) << 8;
	int awaken = 0;

	if (fd.stall[chid])
		return;
	if ((push & 3) != 3) {
		printf("# fake disp: channel %d push buffer target %u is not system memory\n", chid, push & 3);
		return;
	}
	pb = mk_map_phys(phys, 0x1000, MK_CACHE_DEFAULT);
	if (!pb)
		return;
	put &= 0xffc;
	while (get != put && guard++ < 1024) {
		uint32_t hdr = pb[get / 4], op = hdr >> 29, n = (hdr >> 18) & 0x7ff, mthd = hdr & 0xffc;
		if (op == 1) {			/* JUMP */
			get = hdr & 0xffc;
			continue;
		}
		for (uint32_t i = 0; i < n; i++) {
			uint32_t m = op == 2 ? mthd : mthd + i * 4, data = pb[(get + 4 + i * 4) / 4 % 1024];
			log_mthd(chid, m, data);
			if ((chid == 0 && m == 0x084) || (chid != 0 && m == 0x0a0))
				fd.ntfy_ctl[chid] = data;
			if (m == 0x080 && (fd.ntfy_ctl[chid] & 0x40000000) &&
			    (chid != 0 || (fd.ntfy_ctl[chid] & 0x80000000)))
				awaken = 1;
		}
		get = (get + 4 + n * 4) & 0xffc;
	}
	mk_unmap(pb);
	fake_reg_set(g, addr + 4, put);
	if (awaken) {
		fd.awaken |= 1u << chid;
		fake_gpu_raise_irq(g);
	}
}

/* the cursor channels: PIO writes are their methods */
static void pio_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	(void)g;
	log_mthd((addr - 0x640000) / 0x1000, addr & 0xfff, val);
}

static uint32_t pioc_ctrl_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	(void)g; (void)addr;
	return (stored & ~0x00030000u) | (stored & 1 ? 0x00010000u : 0);
}

/* ---- interrupt status ---- */
static uint32_t intr_disp(void)
{
	uint32_t v = fd.awaken ? 0x00000001 : 0;
	for (int h = 0; h < 4; h++)
		if (fd.vbl[h])
			v |= 0x01000000u << h;
	return v;
}

static uint32_t pmc_intr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	uint32_t v = (stored & ~0x04200100u) | fake_fifo_pmc(g);
	(void)addr;
	if (intr_disp())
		v |= 0x04000000;
	if (fd.gpio_stat & fake_reg_get(g, 0x00dc08))
		v |= 0x00200000;
	return v;
}

static uint32_t disp_intr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; (void)stored; return intr_disp(); }
static uint32_t awaken_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; (void)stored; return fd.awaken; }
static void awaken_wr(struct fake_gpu *g, uint32_t addr, uint32_t val) { (void)g; (void)addr; fd.awaken &= ~val; }
static uint32_t vbl_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)stored; return fd.vbl[(addr - 0x6100bc) / 0x800]; }
static void vbl_wr(struct fake_gpu *g, uint32_t addr, uint32_t val) { (void)g; fd.vbl[(addr - 0x6100bc) / 0x800] &= ~val; }
static uint32_t gpio_stat_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored) { (void)g; (void)addr; (void)stored; return fd.gpio_stat; }
static void gpio_stat_wr(struct fake_gpu *g, uint32_t addr, uint32_t val) { (void)g; (void)addr; fd.gpio_stat &= ~val; }

static uint32_t gpio_sense_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	int line = (addr - 0x00d610) / 4;
	(void)g;
	return (stored & ~0x4000u) | (line < NPORT && fd.sink[line].present ? 0x4000 : 0);
}

/* the MMU's TLB flush: free flush slots (23:16) and "flush queued" (15) always read as available */
static uint32_t mmu_flush_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	(void)g; (void)addr;
	return stored | 0x00ff8000;
}

/* SOR power changes (disp/nv50.c nv50_sor_power at 0x61c004, g94_sor_dp_power at 0x61c034): the request bit (31)
 * reads back clear, the change is done */
static uint32_t sor_pwr_rd(struct fake_gpu *g, uint32_t addr, uint32_t stored)
{
	(void)g; (void)addr;
	return stored & ~0x80000000u;
}

/* gf119_sor_hda_eld's data port: (index << 8) | byte, per SOR (0x30 apart) and head (4 apart) */
static void eld_wr(struct fake_gpu *g, uint32_t addr, uint32_t val)
{
	uint32_t k = addr - 0x10ec00, sor = k / 0x30, r = k % 0x30;
	(void)g;
	if (r < 0x10 && sor < 4)
		fd.eld[sor][r / 4][(val >> 8) & 0x7f] = (uint8_t)val;
}

void fake_disp_attach(struct fake_gpu *g)
{
	for (int c = 0; c < NLOG; c++)
		free(fd.log[c]);
	memset(&fd, 0, sizeof(fd));
	fd.g = g;
	for (int h = 0; h < 4; h++) {
		uint32_t user = 0x640000 + (CURS0 + h) * 0x1000;
		fake_reg_hook(g, 0x610490 + (CURS0 + h) * 0x10, pioc_ctrl_rd, NULL);
		fake_range_hook(g, user, 0x1000, NULL, pio_wr);
	}
	for (int p = 0; p < NPORT; p++) {
		fd.bus[p].scl = fd.bus[p].sda_m = fd.bus[p].sda_s = 1;
		fake_reg_hook(g, 0x00d014 + p * 0x20, bus_rd, bus_wr);
		fake_reg_hook(g, 0x00d954 + p * 0x50, aux_ctrl_rd, aux_ctrl_wr);
		fake_reg_hook(g, 0x00d958 + p * 0x50, aux_stat_rd, NULL);
		fake_reg_hook(g, 0x00d610 + p * 4, gpio_sense_rd, NULL);
	}
	for (int c = 0; c < NCHAN; c++)
		fake_reg_hook(g, 0x640000 + c * 0x1000, NULL, put_wr);
	for (int h = 0; h < 4; h++) {
		fake_reg_hook(g, 0x6100bc + h * 0x800, vbl_rd, vbl_wr);
		fake_reg_hook(g, 0x61c004 + h * 0x800, sor_pwr_rd, NULL);
		fake_reg_hook(g, 0x61c034 + h * 0x800, sor_pwr_rd, NULL);
		fake_reg_hook(g, 0x616618 + h * 0x800, sor_pwr_rd, NULL);	/* DP audio enable: done at once */
	}
	fake_range_hook(g, 0x10ec00, 0x30 * 4, NULL, eld_wr);
	fake_reg_hook(g, 0x000100, pmc_intr_rd, NULL);
	fake_reg_hook(g, 0x610088, disp_intr_rd, NULL);
	fake_reg_hook(g, 0x61008c, awaken_rd, awaken_wr);
	fake_reg_hook(g, 0x00dc00, gpio_stat_rd, gpio_stat_wr);
	fake_reg_hook(g, 0x100c80, mmu_flush_rd, NULL);
}

void fake_disp_detach(void)
{
	for (int c = 0; c < NLOG; c++)
		free(fd.log[c]);
	memset(&fd, 0, sizeof(fd));
}

/* ---- the tests' controls ---- */
void fake_disp_sink(int port, int present, const uint8_t *edid, unsigned len, const uint8_t *dpcd, unsigned dpcd_len)
{
	struct sink *s = &fd.sink[port];
	s->present = present;
	s->edid_len = len > sizeof(s->edid) ? sizeof(s->edid) : len;
	if (edid)
		memcpy(s->edid, edid, s->edid_len);
	memset(fd.dpcd[port], 0, sizeof(fd.dpcd[port]));
	if (dpcd)
		memcpy(fd.dpcd[port], dpcd, dpcd_len);
	/* link status as a sink that trained at the first attempt reports it: all lanes clock recovery done,
	 * equalised and symbol-locked, inter-lane aligned (unless the test wants training to fail) */
	if (!fd.lt_fail) {
		fd.dpcd[port][0x202] = fd.dpcd[port][0x203] = 0x77;
		fd.dpcd[port][0x204] = 0x01;
	}
}

void fake_disp_scdc(int port, int present)
{
	struct sink *s = &fd.sink[port];
	s->scdc = present;
	memset(s->scdc_reg, 0, sizeof(s->scdc_reg));
	s->scdc_reg[0x01] = 1;		/* Sink_Version */
	s->scdc_ptr = 0;
	s->scdc_writes = 0;
}

const uint8_t *fake_disp_scdc_regs(int port, int *writes)
{
	if (writes)
		*writes = fd.sink[port].scdc_writes;
	return fd.sink[port].scdc_reg;
}

const uint8_t *fake_disp_eld(int sor, int head) { return fd.eld[sor & 3][head & 3]; }

void fake_disp_lt_fail(int fail)
{
	fd.lt_fail = fail;
	for (int p = 0; p < NPORT; p++) {
		fd.dpcd[p][0x202] = fd.dpcd[p][0x203] = fail ? 0x00 : 0x77;
		fd.dpcd[p][0x204] = fail ? 0x00 : 0x01;
	}
}

const uint8_t *fake_disp_dpcd(int port) { return fd.dpcd[port]; }

int fake_disp_hotplug(int port, int present)
{
	fd.sink[port].present = present;
	fd.gpio_stat |= present ? 1u << port : 1u << (16 + port);
	return fake_gpu_raise_irq(fd.g);
}

int fake_disp_vblank(int head)
{
	if (!(fake_reg_get(fd.g, 0x6100c0 + head * 0x800) & 1))
		return -1;		/* nvkm has not enabled it */
	fd.vbl[head] |= 1;
	return fake_gpu_raise_irq(fd.g);
}

void fake_disp_stall(int chid, int stall)
{
	fd.stall[chid] = stall;
	if (!stall)	/* catch up with whatever was submitted meanwhile */
		put_wr(fd.g, 0x640000 + chid * 0x1000, fake_reg_get(fd.g, 0x640000 + chid * 0x1000));
}

const struct fake_disp_mthd *fake_disp_methods(int chid, size_t *n)
{
	*n = fd.nlog[chid];
	return fd.log[chid];
}

void fake_disp_methods_clear(void)
{
	for (int c = 0; c < NLOG; c++)
		fd.nlog[c] = 0;
}
