/* SPDX-License-Identifier: MIT */
/*
 * A synthetic VBIOS for the host tests, built here byte by byte. It is not an NVIDIA image and holds no NVIDIA
 * data: just enough structure for nvkm's VBIOS code to accept it, laid out from how the MIT parsers in
 * nvkm/subdev/bios read it (image.c/pcir.c: the 0xaa55 signature, the PCIR pointer at 0x18, the PCIR fields and
 * the last-image flag; shadow.c: a 4 KiB header fetch and a zero byte sum; base.c/bit.c: the "\xff\xb8BIT" header
 * with its entry size at +9, entry count at +10 and 6-byte entries from +12; pmu.c: the 'p' v2 entry's pointer to
 * the PMU application table and the 0x30-byte application header; devinit/gm200.c: the 'I' v1 entry of at least
 * 0x1c bytes). Its BIT entries: 'i' (version 00.00.00.00.00), 'I' (all zero) and 'p' (a table with empty PRE_OS
 * (type 1) and DEVINIT (type 4) applications: no code, nothing to load). Every other table (DCB, init scripts,
 * memory tables) is absent, so nvkm stops where it needs real data. It only works for a card that is already
 * POSTed (fakegpu.c says so): a POST would have to run the DEVINIT program, which this image does not have.
 */
#include <stdint.h>
#include <string.h>
#include "host.h"

#define SIZE 0x1000
static uint8_t img[SIZE];

static void w16(uint32_t o, uint16_t v) { img[o] = v; img[o + 1] = v >> 8; }
static void w32(uint32_t o, uint32_t v) { w16(o, v); w16(o + 2, v >> 16); }

const void *vbios_synth(uint64_t *size)
{
	uint32_t pcir = 0x40, bit = 0x100, info = 0x200, initI = 0x240, bitp = 0x280, pmut = 0x2c0, app = 0x300;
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

	img[bit + 0] = 0xff;
	img[bit + 1] = 0xb8;
	memcpy(&img[bit + 2], "BIT", 4);
	img[bit + 9] = 6;			/* entry size */
	img[bit + 10] = 3;			/* entries */
	img[bit + 12] = 'i';
	img[bit + 13] = 0;			/* entry version */
	w16(bit + 14, 5);			/* length */
	w16(bit + 16, info);			/* offset: version bytes, all zero */
	img[bit + 18] = 'I';			/* devinit tables: present, all zero */
	img[bit + 19] = 1;
	w16(bit + 20, 0x1c);
	w16(bit + 22, initI);
	img[bit + 24] = 'p';			/* PMU applications */
	img[bit + 25] = 2;
	w16(bit + 26, 4);
	w16(bit + 28, bitp);
	w32(bitp, pmut);
	img[pmut + 0] = 0x10;			/* table version */
	img[pmut + 1] = 4;			/* header size */
	img[pmut + 2] = 6;			/* entry size */
	img[pmut + 3] = 2;			/* entries */
	img[pmut + 4] = 0x01;			/* PRE_OS */
	w32(pmut + 4 + 2, app);
	img[pmut + 10] = 0x04;			/* DEVINIT */
	w32(pmut + 10 + 2, app);		/* both: one empty application header at app */

	for (int i = 0; i < SIZE - 1; i++)
		sum += img[i];
	img[SIZE - 1] = (uint8_t)-sum;
	*size = SIZE;
	return img;
}
