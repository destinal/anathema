/* SPDX-License-Identifier: MIT */
/*
 * A synthetic VBIOS for the host tests, built here byte by byte. It is not an NVIDIA image and holds no NVIDIA
 * data: every table is laid out from how the MIT parsers in nvkm/subdev/bios read it, with values chosen here for
 * an imaginary GM204 board (4 GiB GDDR5, one DisplayPort and one HDMI connector). The parsers it satisfies:
 *
 *   image.c/pcir.c   the 0xaa55 signature, the PCIR pointer at 0x18, the PCIR fields and the last-image flag;
 *   shadow.c         a header fetch and a zero byte sum;
 *   base.c/bit.c     the "\xff\xb8BIT" header (entry size at +9, count at +10, 6-byte entries from +12);
 *   'i'              version bytes (all zero);
 *   'I' v1           devinit tables, present and zero (devinit/gm200.c wants at least 0x1c bytes);
 *   'p' v2           PMU application table with empty PRE_OS (1) and DEVINIT (4) applications (pmu.c);
 *   'M' v2           (ramcfg.c, M0203.c, M0205.c, M0209.c) +0 ramcfg count, +1 xlat (u16, unused here), +3 M0203
 *                    pointer (u16), +5 M0205 pointer (u32), +9 M0209 pointer (u32):
 *                      M0203 v1.0: one RAMCFG-type entry, strap 0, GDDR5, group 0 (nvkm_fb_bios_memtype);
 *                      M0205 v1.0: the seven GDDR5 link-training data types gk104_ram_train_init_0 requires
 *                                  (0, 1, 4, 6, 7, 8, 9), each pointing at M0209 entry 0 for group 0;
 *                      M0209 v1.0: entry 0, 8-bit values, modulo 1, direct (v02_07 = 1), data all zero;
 *   'P' v2           (rammap.c, timing.c) +4 rammap pointer (u32), +8 timing pointer (u32, absent):
 *                      rammap v1.1 header 0x16 bytes with an empty script list at +0x10/+0x14 (gk104_ram_init),
 *                      one entry (0..0xffff MHz) with one per-group sub-entry, timing index 0xff (no timings);
 *   'd' v1           (dp.c) DP table v4.0: one DP output entry matching any DP output, no scripts, no drive
 *                    level table (so link training programs no vendor drive levels);
 *   DCB v4.0         at the pointer in 0x36 (dcb.c): +4 CCB (i2c.c), +6 signature, +0x0a GPIO (gpio.c), +0x14
 *                    connector table (conn.c); two outputs:
 *                      0: DisplayPort on SOR0 sublink A, CCB 0, connector 0, all heads, 4 lanes at up to 5.4 Gb/s;
 *                      1: TMDS (HDMI) on SOR1 sublink A, CCB 1, connector 1, all heads;
 *                    CCB v4.1 (PMGR entries): 0 = i2c port 0 + AUX channel 0, 1 = i2c port 1 + AUX channel 1;
 *                    GPIO v4.0: line 0 = HPD0 (function 0x07), line 1 = HPD1 (0x08), active high;
 *                    connectors v4.0: 0 = DisplayPort (0x46) on HPD0, 1 = HDMI-A (0x61) on HPD1.
 *
 * 'I' and 'p' (devinit/gm200.c): the PMU application table has PRE_OS (empty) and DEVINIT, a stand-in of our own
 * (fw_standin.h ANV_SI_DEVINIT_MARKER as its boot code, a DMEM image whose argument pointers lead to where the devinit
 * tables and scripts go, 16 bytes each), so that a POST (a resume after the fake card lost power) runs: the fake PMU
 * recognises the stand-in and POSTs the card (fakefalcon.c). No real DEVINIT program or init script is in here.
 */
#include <stdint.h>
#include <string.h>
#include "host.h"
#include "fw_standin.h"

#define SIZE 0x2000
static uint8_t img[SIZE];

static void w8(uint32_t o, uint8_t v) { img[o] = v; }
static void w16(uint32_t o, uint16_t v) { img[o] = v; img[o + 1] = v >> 8; }
static void w32(uint32_t o, uint32_t v) { w16(o, v); w16(o + 2, v >> 16); }

static uint32_t bit_hdr, bit_n;
static void bit_add(char id, uint8_t ver, uint16_t len, uint16_t off)
{
	uint32_t e = bit_hdr + 12 + bit_n++ * 6;
	w8(e + 0, id);
	w8(e + 1, ver);
	w16(e + 2, len);
	w16(e + 4, off);
}

static void memory_tables(void)
{
	const uint32_t M = 0x400, m0203 = 0x420, m0205 = 0x440, m0209 = 0x480;
	const uint32_t P = 0x500, rammap = 0x520;
	static const uint8_t train_types[] = { 0x00, 0x01, 0x04, 0x06, 0x07, 0x08, 0x09 };
	unsigned i;

	bit_add('M', 2, 0x0d, M);
	w8(M + 0, 1);				/* one ramcfg strap value in use */
	w16(M + 1, 0);
	w16(M + 3, m0203);
	w32(M + 5, m0205);
	w32(M + 9, m0209);

	w8(m0203 + 0, 0x10);			/* version */
	w8(m0203 + 1, 7);			/* header size */
	w8(m0203 + 2, 2);			/* entry size */
	w8(m0203 + 3, 1);			/* entries */
	w8(m0203 + 4, 0x00);			/* type: RAMCFG (entries matched by strap) */
	w16(m0203 + 5, 0);
	w8(m0203 + 7 + 0, 0x3);			/* strap 0, GDDR5 */
	w8(m0203 + 7 + 1, 0x0);			/* group 0 */

	w8(m0205 + 0, 0x10);			/* version */
	w8(m0205 + 1, 8);			/* header size */
	w8(m0205 + 2, 1);			/* entry size */
	w8(m0205 + 3, 1);			/* sub-entry size */
	w8(m0205 + 4, 1);			/* sub-entries (ramcfg groups) */
	w8(m0205 + 5, sizeof(train_types));	/* entries */
	w16(m0205 + 6, 0);			/* frequency */
	for (i = 0; i < sizeof(train_types); i++) {
		w8(m0205 + 8 + i * 2 + 0, train_types[i]);
		w8(m0205 + 8 + i * 2 + 1, 0);	/* group 0 -> M0209 entry 0 */
	}

	w8(m0209 + 0, 0x10);			/* version */
	w8(m0209 + 1, 5);			/* header size */
	w8(m0209 + 2, 4);			/* entry size */
	w8(m0209 + 3, 4);			/* data size */
	w8(m0209 + 4, 1);			/* entries */
	w8(m0209 + 5 + 0, 8);			/* 8 bits per value */
	w8(m0209 + 5 + 1, 1);			/* modulo: one value, repeated */
	w8(m0209 + 5 + 2, 1);			/* direct values */
	w8(m0209 + 5 + 3, 0);			/* data (4 bytes at m0209 + 9): zero */

	bit_add('P', 2, 0x10, P);
	w32(P + 4, rammap);
	w32(P + 8, 0);				/* no timing table */

	w8(rammap + 0x00, 0x11);		/* version */
	w8(rammap + 0x01, 0x16);		/* header size */
	w8(rammap + 0x02, 0x12);		/* entry size */
	w8(rammap + 0x03, 0x0a);		/* sub-entry size */
	w8(rammap + 0x04, 1);			/* sub-entries per entry (ramcfg groups) */
	w8(rammap + 0x05, 1);			/* entries */
	w32(rammap + 0x10, 0);			/* script list: none */
	w8(rammap + 0x14, 0);
	w16(rammap + 0x16 + 0, 0);		/* entry 0: 0..65535 MHz */
	w16(rammap + 0x16 + 2, 0xffff);
	w8(rammap + 0x16 + 0x12 + 0, 0xff);	/* sub-entry 0: no timing entry */
}

static void display_tables(void)
{
	const uint32_t dcb = 0x600, ccb = 0x640, gpio = 0x660, conn = 0x680, dpt = 0x6a0, d = 0x6f0;

	w16(0x36, dcb);
	w8(dcb + 0, 0x40);			/* version 4.0 */
	w8(dcb + 1, 0x17);			/* header size */
	w8(dcb + 2, 3);				/* entries (the last is the end marker) */
	w8(dcb + 3, 8);				/* entry size */
	w16(dcb + 4, ccb);
	w32(dcb + 6, 0x4edcbdcb);
	w16(dcb + 0x0a, gpio);
	w16(dcb + 0x14, conn);
	/* 0: DP, SOR0 (or mask 1), connector 0, CCB 0, heads 0-3; conf: 4 lanes, 5.4 Gb/s, sublink A */
	w32(dcb + 0x17 + 0, 0x01000f06 | 0 << 12 | 0 << 4 | 0 << 16);
	w32(dcb + 0x17 + 4, 0x04400010);
	/* 1: TMDS, SOR1 (or mask 2), connector 1, CCB 1, bus 1, heads 0-3; conf: sublink A */
	w32(dcb + 0x1f + 0, 0x02000f02 | 1 << 12 | 1 << 4 | 1 << 16);
	w32(dcb + 0x1f + 4, 0x00000010);
	w32(dcb + 0x27 + 0, 0x0000000e);	/* end of list */

	w8(ccb + 0, 0x41);			/* CCB version 4.1 */
	w8(ccb + 1, 5);
	w8(ccb + 2, 2);
	w8(ccb + 3, 4);
	w32(ccb + 5 + 0, 0 | 0 << 5);		/* i2c port 0, AUX channel 0 */
	w32(ccb + 5 + 4, 1 | 1 << 5);		/* i2c port 1, AUX channel 1 */

	w8(gpio + 0, 0x40);			/* GPIO table 4.0 */
	w8(gpio + 1, 4);
	w8(gpio + 2, 2);
	w8(gpio + 3, 4);
	w32(gpio + 4 + 0, 0 | 0x07 << 8 | 0u << 27 | 1u << 29);	/* line 0: HPD0, high = plugged */
	w32(gpio + 4 + 4, 1 | 0x08 << 8 | 0u << 27 | 1u << 29);	/* line 1: HPD1 */

	w8(conn + 0, 0x40);			/* connector table 4.0 */
	w8(conn + 1, 5);
	w8(conn + 2, 2);
	w8(conn + 3, 4);
	w8(conn + 5 + 0, 0x46);			/* DisplayPort */
	w8(conn + 5 + 1, 0x10);			/* location 0, HPD bit 0 */
	w8(conn + 9 + 0, 0x61);			/* HDMI-A */
	w8(conn + 9 + 1, 0x20);			/* location 0, HPD bit 1 */

	bit_add('d', 1, 2, d);
	w16(d, dpt);
	w8(dpt + 0, 0x40);			/* DP table 4.0 */
	w8(dpt + 1, 0x0a);			/* header size */
	w8(dpt + 2, 2);				/* output pointer size */
	w8(dpt + 3, 1);				/* outputs */
	w8(dpt + 4, 0x11);			/* output entry size */
	w8(dpt + 5, 0);				/* drive levels: none */
	w8(dpt + 6, 0);
	w8(dpt + 7, 0);
	w8(dpt + 8, 0);				/* flags: no MST */
	w16(dpt + 0x0a, dpt + 0x10);
	w16(dpt + 0x10 + 0, 0x0006);		/* matches DCB type DP, internal */
	w16(dpt + 0x10 + 2, 0x0fff);		/* any heads, link and OR */
	/* flags, scripts (0 = none), link-rate table pointer (0 = none): all zero */
}

const void *vbios_synth(uint64_t *size)
{
	uint32_t pcir = 0x40, info = 0x200, initI = 0x240, bitp = 0x280, pmut = 0x2c0, app = 0x300, dev = 0x1000;
	uint32_t dtab = 0x1200, dscr = 0x1220;
	uint8_t sum = 0;

	memset(img, 0, sizeof(img));
	img[0] = 0x55;
	img[1] = 0xaa;
	img[2] = SIZE / 512;
	w16(0x18, pcir);

	w32(pcir + 0x00, 0x52494350);		/* "PCIR" */
	w16(pcir + 0x04, 0x10de);
	w16(pcir + 0x06, 0x13c2);
	w16(pcir + 0x0a, 0x18);			/* structure length */
	img[pcir + 0x0c] = 0;			/* structure revision */
	img[pcir + 0x0d] = 0x00;		/* class code 03 00 00 */
	img[pcir + 0x0e] = 0x00;
	img[pcir + 0x0f] = 0x03;
	w16(pcir + 0x10, SIZE / 512);		/* image length, 512-byte units */
	img[pcir + 0x14] = 0x00;		/* code type: x86 */
	img[pcir + 0x15] = 0x80;		/* last image */

	bit_hdr = 0x100;
	bit_n = 0;
	img[bit_hdr + 0] = 0xff;
	img[bit_hdr + 1] = 0xb8;
	memcpy(&img[bit_hdr + 2], "BIT", 4);
	img[bit_hdr + 9] = 6;			/* entry size */
	bit_add('i', 0, 5, info);		/* version bytes, all zero */
	bit_add('I', 1, 0x1c, initI);		/* devinit tables: present, all zero */
	bit_add('p', 2, 4, bitp);		/* PMU applications */
	w32(bitp, pmut);
	img[pmut + 0] = 0x10;			/* table version */
	img[pmut + 1] = 4;			/* header size */
	img[pmut + 2] = 6;			/* entry size */
	img[pmut + 3] = 2;			/* entries */
	img[pmut + 4] = 0x01;			/* PRE_OS */
	w32(pmut + 4 + 2, app);
	img[pmut + 10] = 0x04;			/* DEVINIT */
	w32(pmut + 10 + 2, dev);		/* PRE_OS: an empty application header at app; DEVINIT: ours at dev */
	/* the DEVINIT application (nvbios_pmuRm): init vector, argument pointer, boot code (0x40 bytes at IMEM 0x100, the
	 * marker), no other code, a DMEM image of 0x100 bytes at DMEM 0 right after the boot code */
	w32(dev + 0x08, ANV_SI_DEVINIT_VEC);	/* init_addr_pmu */
	w32(dev + 0x0c, 0x00);			/* args_addr_pmu */
	w32(dev + 0x10, ANV_SI_DEVINIT_VEC);	/* boot_addr_pmu base */
	w32(dev + 0x18, 0);			/* boot start */
	w32(dev + 0x1c, 0x40);			/* boot end: 0x40 bytes */
	w32(dev + 0x20, 0);			/* code size */
	w32(dev + 0x24, 0x40);			/* data: after the boot code */
	w32(dev + 0x28, 0);			/* data_addr_pmu */
	w32(dev + 0x2c, 0x100);			/* data size */
	memcpy(&img[dev + 0x30], ANV_SI_DEVINIT_MARKER, sizeof(ANV_SI_DEVINIT_MARKER));
	/* DMEM image: [0x08] -> the argument block at 0x40; its [0x08] and [0x10]: where the tables and scripts go */
	w32(dev + 0x30 + 0x40 + 0x08, 0x40);
	w32(dev + 0x30 + 0x40 + 0x40 + 0x08, 0x80);
	w32(dev + 0x30 + 0x40 + 0x40 + 0x10, 0xc0);
	/* 'I' v1 (0x1c bytes): no script table (+0x00), the devinit tables (+0x14/+0x16) and scripts (+0x18/+0x1a) */
	w16(initI + 0x14, dtab);
	w16(initI + 0x16, 0x10);
	w16(initI + 0x18, dscr);
	w16(initI + 0x1a, 0x10);
	memcpy(&img[dtab], "ANV-DEVINIT-TABS", 16);
	memcpy(&img[dscr], "ANV-DEVINIT-SCRS", 16);
	memory_tables();
	display_tables();
	img[bit_hdr + 10] = bit_n;		/* entries */

	for (int i = 0; i < SIZE - 1; i++)
		sum += img[i];
	img[SIZE - 1] = (uint8_t)-sum;
	*size = SIZE;
	return img;
}
